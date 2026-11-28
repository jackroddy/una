use std::collections::HashMap;

use glow::HasContext;

use crate::grid::{Point, Rect, Size};
use crate::scene::{Face, Filter, ImageId, Scene, Shape};
use crate::text::{Fonts, char_columns};
use crate::theme::Rgba;

const FIRST_ATLAS: u32 = 1024;
const LARGEST_ATLAS: u32 = 4096;

/// What the fragment shader draws for a vertex.
const SHAPE: f32 = 0.0;
const GLYPH: f32 = 1.0;
const IMAGE: f32 = 2.0;
const GRADIENT: f32 = 3.0;

const VERTEX_SHADER: &str = r#"#version 300 es
uniform vec2 viewport;
in vec2 position;
in vec2 uv;
in vec2 local;
in vec2 half_size;
in float radius;
in float border_width;
in float kind;
in vec4 fill;
in vec4 border;
out vec2 v_uv;
out vec2 v_local;
flat out vec2 v_half_size;
flat out float v_radius;
flat out float v_border_width;
flat out float v_kind;
out vec4 v_fill;
out vec4 v_border;

void main() {
    vec2 clip = position / viewport * 2.0 - 1.0;
    gl_Position = vec4(clip.x, -clip.y, 0.0, 1.0);
    v_uv = uv;
    v_local = local;
    v_half_size = half_size;
    v_radius = radius;
    v_border_width = border_width;
    v_kind = kind;
    v_fill = fill;
    v_border = border;
}
"#;

const FRAGMENT_SHADER: &str = r#"#version 300 es
precision highp float;
uniform sampler2D atlas;
uniform sampler2D image;
in vec2 v_uv;
in vec2 v_local;
flat in vec2 v_half_size;
flat in float v_radius;
flat in float v_border_width;
flat in float v_kind;
in vec4 v_fill;
in vec4 v_border;
out vec4 color;

float distance_to_edge(vec2 point, vec2 half_size, float corner) {
    vec2 q = abs(point) - half_size + corner;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - corner;
}

void main() {
    if (v_kind < 0.5) {
        float distance = distance_to_edge(v_local, v_half_size, v_radius);
        float outside = clamp(0.5 - distance, 0.0, 1.0);
        float inside = clamp(0.5 - (distance + v_border_width), 0.0, 1.0);
        color = mix(v_border, v_fill, inside) * outside;
    } else if (v_kind < 1.5) {
        color = v_fill * texelFetch(atlas, ivec2(v_uv), 0).r;
    } else if (v_kind < 2.5) {
        color = texture(image, v_uv / vec2(textureSize(image, 0)));
    } else {
        float down = v_local.y / (2.0 * v_half_size.y) + 0.5;
        color = mix(v_fill, v_border, down);
    }
}
"#;

/// One corner of a triangle, as the vertex shader reads it.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Debug)]
struct Vertex {
    position: [f32; 2],

    /// The texel in the atlas or the image, for a glyph or an image.
    uv: [f32; 2],

    /// The offset from the shape's centre, for a rectangle.
    local: [f32; 2],
    half_size: [f32; 2],
    radius: f32,
    border_width: f32,
    kind: f32,

    /// The fill, or a glyph's colour, premultiplied.
    //
    // fill and border are interpolated across a shape, not flat, for a
    // gradient. every other shape gives its four corners the same ones
    fill: [f32; 4],
    border: [f32; 4],
}

/// The attributes of `Vertex`, by name, with their counts of floats.
const ATTRIBUTES: [(&str, i32); 9] = [
    ("position", 2),
    ("uv", 2),
    ("local", 2),
    ("half_size", 2),
    ("radius", 1),
    ("border_width", 1),
    ("kind", 1),
    ("fill", 4),
    ("border", 4),
];

/// A run of vertices drawn with one set of GL state.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Draw {
    first: usize,
    count: usize,
    scissor: Option<Rect>,
    image: Option<(ImageId, Filter)>,

    /// Off for a hole, which replaces what is under it.
    blend: bool,
}

/// A scene turned into vertices, ready to upload and draw.
#[derive(Default, Debug)]
struct Batch {
    vertices: Vec<Vertex>,
    draws: Vec<Draw>,
}

impl Batch {
    fn push(
        &mut self,
        corners: [Vertex; 4],
        scissor: Option<Rect>,
        image: Option<(ImageId, Filter)>,
        blend: bool,
    ) {
        let [top_left, top_right, bottom_left, bottom_right] = corners;
        let first = self.vertices.len();
        self.vertices.extend([
            top_left,
            top_right,
            bottom_left,
            top_right,
            bottom_right,
            bottom_left,
        ]);
        match self.draws.last_mut() {
            Some(draw)
                if draw.scissor == scissor
                    && draw.image == image
                    && draw.blend == blend
                    && draw.first + draw.count == first =>
            {
                draw.count += 6;
            }
            _ => self.draws.push(Draw {
                first,
                count: 6,
                scissor,
                image,
                blend,
            }),
        }
    }
}

/// The four corners of `rect`, each made by `vertex` from its position
/// and its offset from the rectangle's centre.
fn corners(rect: Rect, vertex: impl Fn([f32; 2], [f32; 2]) -> Vertex) -> [Vertex; 4] {
    let (left, top) = (rect.x as f32, rect.y as f32);
    let (right, bottom) = (rect.right() as f32, rect.bottom() as f32);
    let half = [rect.width as f32 / 2.0, rect.height as f32 / 2.0];
    [
        vertex([left, top], [-half[0], -half[1]]),
        vertex([right, top], [half[0], -half[1]]),
        vertex([left, bottom], [-half[0], half[1]]),
        vertex([right, bottom], [half[0], half[1]]),
    ]
}

fn premultiplied(color: Rgba) -> [f32; 4] {
    let alpha = color[3];
    [color[0] * alpha, color[1] * alpha, color[2] * alpha, alpha]
}

fn rounded(rect: Rect, radius: i32, fill: Rgba, border: Rgba, border_width: i32) -> [Vertex; 4] {
    let half = [rect.width as f32 / 2.0, rect.height as f32 / 2.0];
    let radius = (radius as f32).clamp(0.0, half[0].min(half[1]));
    corners(rect, |position, local| Vertex {
        position,
        uv: [0.0; 2],
        local,
        half_size: half,
        radius,
        border_width: border_width as f32,
        kind: SHAPE,
        fill: premultiplied(fill),
        border: premultiplied(border),
    })
}

/// A line's quad, turned to run from `from` to `to`, with `local` and
/// `half_size` along and across it.
fn line(from: Point, to: Point, width: i32, color: Rgba) -> [Vertex; 4] {
    let start = [from.x as f32 + 0.5, from.y as f32 + 0.5];
    let end = [to.x as f32 + 0.5, to.y as f32 + 0.5];
    let (dx, dy) = (end[0] - start[0], end[1] - start[1]);
    let length = (dx * dx + dy * dy).sqrt();
    let along = if length > 0.0 {
        [dx / length, dy / length]
    } else {
        [1.0, 0.0]
    };
    let across = [-along[1], along[0]];
    let half = [(length + width as f32) / 2.0, width as f32 / 2.0];
    let centre = [(start[0] + end[0]) / 2.0, (start[1] + end[1]) / 2.0];
    let color = premultiplied(color);
    let corner = |a: f32, b: f32| {
        let local = [a * half[0], b * half[1]];
        Vertex {
            position: [
                centre[0] + along[0] * local[0] + across[0] * local[1],
                centre[1] + along[1] * local[0] + across[1] * local[1],
            ],
            uv: [0.0; 2],
            local,
            half_size: half,
            radius: 0.0,
            border_width: 0.0,
            kind: SHAPE,
            fill: color,
            border: color,
        }
    };
    [
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(-1.0, 1.0),
        corner(1.0, 1.0),
    ]
}

fn gradient(rect: Rect, corner_colors: [Rgba; 4]) -> [Vertex; 4] {
    let half = [rect.width as f32 / 2.0, rect.height as f32 / 2.0];
    let mut vertices = corners(rect, |position, local| Vertex {
        position,
        uv: [0.0; 2],
        local,
        half_size: half,
        radius: 0.0,
        border_width: 0.0,
        kind: GRADIENT,
        fill: [0.0; 4],
        border: [0.0; 4],
    });

    // each corner carries the colours of the top and bottom edges at its
    // x, so fill and border vary only across, the same in both triangles,
    // and the shader mixes them down: bilinear, with no seam on the
    // diagonal
    let [top_left, top_right, bottom_left, bottom_right] = corner_colors.map(premultiplied);
    let edges = [
        (top_left, bottom_left),
        (top_right, bottom_right),
        (top_left, bottom_left),
        (top_right, bottom_right),
    ];
    for (vertex, (top, bottom)) in vertices.iter_mut().zip(edges) {
        vertex.fill = top;
        vertex.border = bottom;
    }
    vertices
}

fn textured(rect: Rect, source: Rect, kind: f32, color: Rgba) -> [Vertex; 4] {
    let mut vertices = corners(rect, |position, local| Vertex {
        position,
        uv: [0.0; 2],
        local,
        half_size: [0.0; 2],
        radius: 0.0,
        border_width: 0.0,
        kind,
        fill: premultiplied(color),
        border: [0.0; 4],
    });
    let (left, top) = (source.x as f32, source.y as f32);
    let (right, bottom) = (source.right() as f32, source.bottom() as f32);
    let uvs = [[left, top], [right, top], [left, bottom], [right, bottom]];
    for (vertex, uv) in vertices.iter_mut().zip(uvs) {
        vertex.uv = uv;
    }
    vertices
}

/// The atlas ran out of room at its largest size.
#[derive(Debug)]
struct Full;

/// Where one glyph's mask lies in the atlas, and where it goes on its cell.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Slot {
    texels: Rect,
    left: i32,
    top: i32,
}

/// A row of the atlas that holds glyphs of about one height.
struct Shelf {
    y: u32,
    height: u32,
    x: u32,
}

/// The glyph atlas as the CPU holds it: one byte of coverage per texel,
/// packed in shelves.
struct Atlas {
    size: u32,
    texels: Vec<u8>,
    shelves: Vec<Shelf>,
    glyphs: HashMap<(Face, char), Option<Slot>>,

    /// The rows written since the last upload.
    dirty: Option<(u32, u32)>,

    /// Whether the texture must be made again at `size`.
    resized: bool,
}

impl Atlas {
    fn new() -> Atlas {
        Atlas {
            size: FIRST_ATLAS,
            texels: vec![0; (FIRST_ATLAS * FIRST_ATLAS) as usize],
            shelves: Vec::new(),
            glyphs: HashMap::new(),
            dirty: None,
            resized: true,
        }
    }

    fn clear(&mut self) {
        *self = Atlas::new();
    }

    /// The slot of `character` in `face`, rasterizing it on a miss.
    fn slot(
        &mut self,
        fonts: &mut Fonts,
        face: Face,
        character: char,
    ) -> Result<Option<Slot>, Full> {
        if let Some(&slot) = self.glyphs.get(&(face, character)) {
            return Ok(slot);
        }
        let slot = match fonts.glyph(face, character) {
            Some(glyph) if glyph.width > 0 && glyph.height > 0 => {
                let (x, y) = self.place(glyph.width, glyph.height)?;
                for row in 0..glyph.height {
                    let from = (row * glyph.width) as usize;
                    let to = ((y + row) * self.size + x) as usize;
                    self.texels[to..to + glyph.width as usize]
                        .copy_from_slice(&glyph.coverage[from..from + glyph.width as usize]);
                }
                let (first, last) = self.dirty.unwrap_or((y, y + glyph.height));
                self.dirty = Some((first.min(y), last.max(y + glyph.height)));
                Some(Slot {
                    texels: Rect {
                        x: x as i32,
                        y: y as i32,
                        width: glyph.width as i32,
                        height: glyph.height as i32,
                    },
                    left: glyph.left,
                    top: glyph.top,
                })
            }
            _ => None,
        };
        self.glyphs.insert((face, character), slot);
        Ok(slot)
    }

    /// The top left texel of free room for a mask of `width` by `height`,
    /// growing the atlas when it has none.
    fn place(&mut self, width: u32, height: u32) -> Result<(u32, u32), Full> {
        // a texel of padding right and below keeps masks apart
        let (width, height) = (width + 1, height + 1);
        loop {
            let size = self.size;
            let fits = |shelf: &&mut Shelf| {
                shelf.height >= height
                    && shelf.height <= height + height / 4 + 2
                    && shelf.x + width <= size
            };
            if let Some(shelf) = self.shelves.iter_mut().find(fits) {
                let x = shelf.x;
                shelf.x += width;
                return Ok((x, shelf.y));
            }
            let y = self
                .shelves
                .last()
                .map_or(0, |shelf| shelf.y + shelf.height);
            if y + height <= size && width <= size {
                self.shelves.push(Shelf {
                    y,
                    height,
                    x: width,
                });
                return Ok((0, y));
            }
            if size >= LARGEST_ATLAS {
                return Err(Full);
            }
            self.grow();
        }
    }

    /// Doubles the atlas, keeping every mask at its texel.
    fn grow(&mut self) {
        let (old, size) = (self.size as usize, self.size as usize * 2);
        let mut texels = vec![0; size * size];
        for row in 0..old {
            texels[row * size..row * size + old]
                .copy_from_slice(&self.texels[row * old..(row + 1) * old]);
        }
        self.size = size as u32;
        self.texels = texels;
        self.resized = true;
    }
}

/// `scene` as vertices for a window of `size`, with the glyphs it uses
/// placed in `atlas`.
fn build(scene: &Scene, size: Size, atlas: &mut Atlas, fonts: &mut Fonts) -> Result<Batch, Full> {
    let mut batch = Batch::default();
    let window = Rect {
        x: 0,
        y: 0,
        width: size.width,
        height: size.height,
    };
    let mut clips: Vec<Rect> = Vec::new();
    for shape in &scene.shapes {
        let scissor = clips.last().copied();
        match shape {
            &Shape::Rect { rect, color } => {
                batch.push(rounded(rect, 0, color, color, 0), scissor, None, true);
            }
            &Shape::Rounded {
                rect,
                radius,
                fill,
                border,
                border_width,
            } => {
                batch.push(
                    rounded(rect, radius, fill, border, border_width),
                    scissor,
                    None,
                    true,
                );
            }
            Shape::Text {
                at,
                text,
                face,
                color,
            } => {
                let cell_width = fonts.font(*face).cell_width as i32;
                let mut pen = at.x;
                for character in text.chars() {
                    if let Some(slot) = atlas.slot(fonts, *face, character)? {
                        let rect = Rect {
                            x: pen + slot.left,
                            y: at.y + slot.top,
                            width: slot.texels.width,
                            height: slot.texels.height,
                        };
                        batch.push(
                            textured(rect, slot.texels, GLYPH, *color),
                            scissor,
                            None,
                            true,
                        );
                    }
                    pen += char_columns(character) as i32 * cell_width;
                }
            }
            &Shape::Image {
                image,
                source,
                rect,
                filter,
            } => {
                let white = [1.0; 4];
                batch.push(
                    textured(rect, source, IMAGE, white),
                    scissor,
                    Some((image, filter)),
                    true,
                );
            }
            &Shape::Line {
                from,
                to,
                width,
                color,
            } => {
                batch.push(line(from, to, width, color), scissor, None, true);
            }
            &Shape::Gradient { rect, corners } => {
                batch.push(gradient(rect, corners), scissor, None, true);
            }
            &Shape::Hole { rect } => {
                let clear = [0.0; 4];
                batch.push(rounded(rect, 0, clear, clear, 0), scissor, None, false);
            }
            &Shape::Clip { rect } => {
                let outer = clips.last().copied().unwrap_or(window);
                clips.push(outer.intersect(rect));
            }
            Shape::Unclip => {
                clips.pop();
            }
        }
    }
    Ok(batch)
}

/// Draws a `Scene` with OpenGL ES 3.
pub struct Painter {
    gl: glow::Context,
    program: glow::Program,
    vertex_array: glow::VertexArray,
    buffer: glow::Buffer,
    viewport: Option<glow::UniformLocation>,
    atlas: Atlas,
    atlas_texture: glow::Texture,
    images: HashMap<ImageId, glow::Texture>,
    next_image: u32,
}

impl Painter {
    /// # Panics
    ///
    /// When the shaders fail to compile or link, or GL cannot make an
    /// object.
    pub fn new(gl: glow::Context) -> Painter {
        // SAFETY: every call below passes GL objects made here, and the
        // attribute layout matches Vertex, which is repr(C) and all f32
        unsafe {
            let program = gl.create_program().expect("a GL program");
            let mut shaders = Vec::new();
            for (kind, source) in [
                (glow::VERTEX_SHADER, VERTEX_SHADER),
                (glow::FRAGMENT_SHADER, FRAGMENT_SHADER),
            ] {
                let shader = gl.create_shader(kind).expect("a GL shader");
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                assert!(
                    gl.get_shader_compile_status(shader),
                    "{}",
                    gl.get_shader_info_log(shader)
                );
                gl.attach_shader(program, shader);
                shaders.push(shader);
            }
            gl.link_program(program);
            assert!(
                gl.get_program_link_status(program),
                "{}",
                gl.get_program_info_log(program)
            );
            for shader in shaders {
                gl.detach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.use_program(Some(program));
            gl.uniform_1_i32(gl.get_uniform_location(program, "atlas").as_ref(), 0);
            gl.uniform_1_i32(gl.get_uniform_location(program, "image").as_ref(), 1);
            let viewport = gl.get_uniform_location(program, "viewport");

            let vertex_array = gl.create_vertex_array().expect("a GL vertex array");
            let buffer = gl.create_buffer().expect("a GL buffer");
            gl.bind_vertex_array(Some(vertex_array));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            let stride = size_of::<Vertex>() as i32;
            let mut offset = 0;
            for (name, count) in ATTRIBUTES {
                let location = gl
                    .get_attrib_location(program, name)
                    .expect("every attribute is used");
                gl.enable_vertex_attrib_array(location);
                gl.vertex_attrib_pointer_f32(location, count, glow::FLOAT, false, stride, offset);
                offset += count * size_of::<f32>() as i32;
            }

            let atlas_texture = gl.create_texture().expect("a GL texture");
            gl.bind_texture(glow::TEXTURE_2D, Some(atlas_texture));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::NEAREST as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::NEAREST as i32,
            );
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);

            Painter {
                gl,
                program,
                vertex_array,
                buffer,
                viewport,
                atlas: Atlas::new(),
                atlas_texture,
                images: HashMap::new(),
                next_image: 0,
            }
        }
    }

    /// Paints `scene` over the whole of a window `size` pixels large.
    pub fn paint(&mut self, scene: &Scene, size: Size, fonts: &mut Fonts) {
        let batch = match build(scene, size, &mut self.atlas, fonts) {
            Ok(batch) => batch,
            Err(Full) => {
                self.atlas.clear();
                build(scene, size, &mut self.atlas, fonts).unwrap_or_default()
            }
        };
        let gl = &self.gl;

        // SAFETY: the objects bound are the painter's own, and the vertex
        // bytes are a slice of repr(C) Vertex values that outlive the call
        unsafe {
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vertex_array));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.atlas_texture));
            upload_atlas(gl, &mut self.atlas);

            gl.viewport(0, 0, size.width, size.height);
            gl.uniform_2_f32(
                self.viewport.as_ref(),
                size.width as f32,
                size.height as f32,
            );
            gl.disable(glow::SCISSOR_TEST);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);

            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.buffer));
            let bytes = std::slice::from_raw_parts(
                batch.vertices.as_ptr() as *const u8,
                std::mem::size_of_val(batch.vertices.as_slice()),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);

            for draw in &batch.draws {
                match draw.scissor {
                    Some(rect) => {
                        gl.enable(glow::SCISSOR_TEST);
                        let bottom = size.height - rect.bottom();
                        gl.scissor(rect.x, bottom, rect.width.max(0), rect.height.max(0));
                    }
                    None => gl.disable(glow::SCISSOR_TEST),
                }
                if draw.blend {
                    gl.enable(glow::BLEND);
                } else {
                    gl.disable(glow::BLEND);
                }
                if let Some((image, filter)) = draw.image {
                    let Some(&texture) = self.images.get(&image) else {
                        continue;
                    };
                    gl.active_texture(glow::TEXTURE1);
                    gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                    let filter = match filter {
                        Filter::Nearest => glow::NEAREST,
                        Filter::Linear => glow::LINEAR,
                    } as i32;
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, filter);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, filter);
                    gl.active_texture(glow::TEXTURE0);
                }
                gl.draw_arrays(glow::TRIANGLES, draw.first as i32, draw.count as i32);
            }
        }
    }

    /// Holds an image of `width` by `height` pixels, from straight-alpha
    /// RGBA bytes, until `drop_image`.
    ///
    /// # Panics
    ///
    /// When `rgba` is not four bytes per pixel.
    pub fn image(&mut self, width: u32, height: u32, rgba: &[u8]) -> ImageId {
        assert_eq!(rgba.len(), (width * height * 4) as usize);
        let id = ImageId(self.next_image);
        self.next_image += 1;
        self.upload_image(id, width, height, &premultiply(rgba));
        id
    }

    /// Holds an image under `id`, from RGBA bytes with alpha
    /// premultiplied, until `drop_image`.
    pub(crate) fn upload_image(
        &mut self,
        id: ImageId,
        width: u32,
        height: u32,
        premultiplied: &[u8],
    ) {
        assert_eq!(premultiplied.len(), (width * height * 4) as usize);
        let gl = &self.gl;

        // SAFETY: the texture is made here, and `premultiplied` holds
        // width * height RGBA pixels
        let texture = unsafe {
            let texture = gl.create_texture().expect("a GL texture");
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                width as i32,
                height as i32,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(premultiplied)),
            );
            gl.active_texture(glow::TEXTURE0);
            texture
        };
        self.images.insert(id, texture);
    }

    pub fn drop_image(&mut self, image: ImageId) {
        if let Some(texture) = self.images.remove(&image) {
            // SAFETY: the texture is the painter's own and is no longer
            // reachable through `images`
            unsafe { self.gl.delete_texture(texture) };
        }
    }

    /// Empties the glyph atlas, as after a change of font or scale.
    pub fn reset_glyphs(&mut self) {
        self.atlas.clear();
    }
}

/// Straight-alpha RGBA bytes with each colour multiplied by its alpha.
pub(crate) fn premultiply(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| {
            let alpha = pixel[3] as u32;
            let channel = |value: u8| ((value as u32 * alpha + 127) / 255) as u8;
            [
                channel(pixel[0]),
                channel(pixel[1]),
                channel(pixel[2]),
                pixel[3],
            ]
        })
        .collect()
}

/// Sends the atlas's new rows to the bound texture, or the whole atlas
/// when it was made again.
///
/// # Safety
///
/// The atlas texture is bound to `TEXTURE_2D` on the active unit.
unsafe fn upload_atlas(gl: &glow::Context, atlas: &mut Atlas) {
    let size = atlas.size as i32;
    unsafe {
        if atlas.resized {
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::R8 as i32,
                size,
                size,
                0,
                glow::RED,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&atlas.texels)),
            );
        } else if let Some((first, last)) = atlas.dirty {
            let rows = &atlas.texels[(first * atlas.size) as usize..(last * atlas.size) as usize];
            gl.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                0,
                first as i32,
                size,
                (last - first) as i32,
                glow::RED,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(rows)),
            );
        }
    }
    atlas.resized = false;
    atlas.dirty = None;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Point;

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn batch(shapes: Vec<Shape>, fonts: &mut Fonts) -> (Batch, Atlas) {
        let mut scene = Scene::new(Size {
            width: 10,
            height: 20,
        });
        scene.shapes = shapes;
        let mut atlas = Atlas::new();
        (build(&scene, WINDOW, &mut atlas, fonts).unwrap(), atlas)
    }

    fn positions(batch: &Batch) -> Vec<[f32; 2]> {
        batch
            .vertices
            .iter()
            .map(|vertex| vertex.position)
            .collect()
    }

    #[test]
    fn a_rect_is_two_triangles_over_its_pixels_in_its_colour_premultiplied() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let shapes = vec![Shape::Rect {
            rect: rect(10, 20, 30, 40),
            color: [1.0, 0.5, 0.0, 0.5],
        }];
        let (batch, _) = batch(shapes, &mut fonts);
        assert_eq!(
            positions(&batch),
            [
                [10.0, 20.0],
                [40.0, 20.0],
                [10.0, 60.0],
                [40.0, 20.0],
                [40.0, 60.0],
                [10.0, 60.0]
            ]
        );
        let vertex = batch.vertices[0];
        assert_eq!(vertex.fill, [0.5, 0.25, 0.0, 0.5]);
        assert_eq!(
            (vertex.kind, vertex.radius, vertex.border_width),
            (SHAPE, 0.0, 0.0)
        );
        assert_eq!(vertex.local, [-15.0, -20.0]);
        assert_eq!(vertex.half_size, [15.0, 20.0]);
        assert_eq!(batch.draws.len(), 1);
        assert!(batch.draws[0].blend);
    }

    #[test]
    fn a_rounded_rect_keeps_its_border_and_its_radius_is_at_most_half_its_shorter_side() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let shapes = vec![Shape::Rounded {
            rect: rect(0, 0, 40, 10),
            radius: 12,
            fill: [1.0; 4],
            border: [0.0, 0.0, 1.0, 1.0],
            border_width: 2,
        }];
        let (batch, _) = batch(shapes, &mut fonts);
        let vertex = batch.vertices[0];
        assert_eq!(vertex.radius, 5.0);
        assert_eq!(vertex.border_width, 2.0);
        assert_eq!(vertex.border, [0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn shapes_drawn_with_the_same_state_share_one_draw() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let red = [1.0, 0.0, 0.0, 1.0];
        let shapes = vec![
            Shape::Rect {
                rect: rect(0, 0, 10, 10),
                color: red,
            },
            Shape::Rect {
                rect: rect(20, 0, 10, 10),
                color: red,
            },
            Shape::Hole {
                rect: rect(40, 0, 10, 10),
            },
            Shape::Rect {
                rect: rect(60, 0, 10, 10),
                color: red,
            },
        ];
        let (batch, _) = batch(shapes, &mut fonts);
        let draws: Vec<(usize, usize, bool)> = (batch.draws.iter())
            .map(|draw| (draw.first, draw.count, draw.blend))
            .collect();
        assert_eq!(draws, [(0, 12, true), (12, 6, false), (18, 6, true)]);
    }

    #[test]
    fn a_hole_writes_transparent_with_blending_off() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let (batch, _) = batch(
            vec![Shape::Hole {
                rect: rect(5, 5, 10, 10),
            }],
            &mut fonts,
        );
        assert_eq!(batch.vertices[0].fill, [0.0; 4]);
        assert!(!batch.draws[0].blend);
    }

    #[test]
    fn a_line_along_a_column_covers_whole_pixels_from_its_first_to_its_last() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let shapes = vec![Shape::Line {
            from: Point { x: 10, y: 20 },
            to: Point { x: 10, y: 29 },
            width: 1,
            color: [1.0; 4],
        }];
        let (batch, _) = batch(shapes, &mut fonts);
        let mut xs: Vec<f32> = positions(&batch).iter().map(|at| at[0]).collect();
        let mut ys: Vec<f32> = positions(&batch).iter().map(|at| at[1]).collect();
        xs.sort_by(f32::total_cmp);
        ys.sort_by(f32::total_cmp);
        assert_eq!((xs[0], xs[5]), (10.0, 11.0));
        assert_eq!((ys[0], ys[5]), (20.0, 30.0));
        assert_eq!(batch.vertices[0].half_size, [5.0, 0.5]);
        assert_eq!(batch.vertices[0].kind, SHAPE);
    }

    #[test]
    fn a_diagonal_line_is_turned_to_run_between_its_points() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let shapes = vec![Shape::Line {
            from: Point { x: 0, y: 0 },
            to: Point { x: 30, y: 40 },
            width: 2,
            color: [1.0; 4],
        }];
        let (batch, _) = batch(shapes, &mut fonts);
        let vertex = batch.vertices[0];
        assert_eq!(vertex.half_size, [26.0, 1.0]);
        assert_eq!(vertex.local, [-26.0, -1.0]);

        // 26 back along (0.6, 0.8) and 1 across (-0.8, 0.6) from the
        // centre at (15.5, 20.5)
        let expected = [15.5 - 26.0 * 0.6 + 0.8, 20.5 - 26.0 * 0.8 - 0.6];
        assert!((vertex.position[0] - expected[0]).abs() < 1e-4);
        assert!((vertex.position[1] - expected[1]).abs() < 1e-4);
    }

    #[test]
    fn a_gradient_gives_each_corner_the_top_and_bottom_colours_at_its_column() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let [white, red, black, blue] = [
            [1.0; 4],
            [1.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0, 1.0],
        ];
        let shapes = vec![Shape::Gradient {
            rect: rect(0, 0, 20, 10),
            corners: [white, red, black, blue],
        }];
        let (batch, _) = batch(shapes, &mut fonts);
        let corners: Vec<([f32; 2], [f32; 4], [f32; 4])> = (batch.vertices.iter())
            .map(|vertex| (vertex.position, vertex.fill, vertex.border))
            .collect();
        assert_eq!(
            corners[..5],
            [
                ([0.0, 0.0], white, black),
                ([20.0, 0.0], red, blue),
                ([0.0, 10.0], white, black),
                ([20.0, 0.0], red, blue),
                ([20.0, 10.0], red, blue),
            ]
        );
        assert_eq!(batch.vertices[0].kind, GRADIENT);
    }

    #[test]
    fn an_image_is_drawn_from_its_source_texels_with_its_own_texture_and_filter() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let shapes = vec![Shape::Image {
            image: ImageId(3),
            source: rect(1, 2, 8, 4),
            rect: rect(100, 100, 16, 8),
            filter: Filter::Linear,
        }];
        let (batch, _) = batch(shapes, &mut fonts);
        let uvs: Vec<[f32; 2]> = batch.vertices.iter().map(|vertex| vertex.uv).collect();
        assert_eq!(uvs[..3], [[1.0, 2.0], [9.0, 2.0], [1.0, 6.0]]);
        assert_eq!(batch.vertices[0].kind, IMAGE);
        assert_eq!(batch.draws[0].image, Some((ImageId(3), Filter::Linear)));
    }

    #[test]
    fn text_places_each_glyph_on_its_cell_and_a_wide_character_takes_two() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let cell = fonts.chrome.cell_width as i32;
        let shapes = vec![Shape::Text {
            at: Point { x: 50, y: 60 },
            text: "a 日b".to_string(),
            face: Face::Chrome,
            color: [1.0; 4],
        }];
        let (batch, atlas) = batch(shapes, &mut fonts);
        assert_eq!(batch.vertices.len(), 3 * 6);
        let a = atlas.glyphs[&(Face::Chrome, 'a')].unwrap();
        let b = atlas.glyphs[&(Face::Chrome, 'b')].unwrap();
        assert_eq!(atlas.glyphs[&(Face::Chrome, ' ')], None);
        assert_eq!(
            batch.vertices[0].position,
            [(50 + a.left) as f32, (60 + a.top) as f32]
        );
        let b_left = 50 + 4 * cell + b.left;
        assert_eq!(
            batch.vertices[12].position,
            [b_left as f32, (60 + b.top) as f32]
        );
        assert_eq!(batch.vertices[0].uv, [a.texels.x as f32, a.texels.y as f32]);
        assert_eq!(batch.vertices[0].kind, GLYPH);
    }

    #[test]
    fn a_glyph_used_twice_is_placed_in_the_atlas_once() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let text = |text: &str| Shape::Text {
            at: Point { x: 0, y: 0 },
            text: text.to_string(),
            face: Face::Chrome,
            color: [1.0; 4],
        };
        let (batch, atlas) = batch(vec![text("aa"), text("a")], &mut fonts);
        assert_eq!(atlas.glyphs.len(), 1);
        assert_eq!(atlas.shelves.len(), 1);
        assert_eq!(batch.vertices[0].uv, batch.vertices[6].uv);
    }

    #[test]
    fn nested_clips_intersect_and_an_unclip_restores_the_outer_clip() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let dot = |x| Shape::Rect {
            rect: rect(x, 0, 1, 1),
            color: [1.0; 4],
        };
        let shapes = vec![
            dot(0),
            Shape::Clip {
                rect: rect(10, 10, 100, 100),
            },
            dot(1),
            Shape::Clip {
                rect: rect(50, 0, 100, 30),
            },
            dot(2),
            Shape::Unclip,
            dot(3),
            Shape::Unclip,
            dot(4),
        ];
        let (batch, _) = batch(shapes, &mut fonts);
        let scissors: Vec<Option<Rect>> = batch.draws.iter().map(|draw| draw.scissor).collect();
        assert_eq!(
            scissors,
            [
                None,
                Some(rect(10, 10, 100, 100)),
                Some(rect(50, 10, 60, 20)),
                Some(rect(10, 10, 100, 100)),
                None,
            ]
        );
    }

    #[test]
    fn a_clip_is_kept_inside_the_window() {
        let mut fonts = Fonts::load(crate::theme::DEFAULT_FONT, 14.0, 14.0).unwrap();
        let shapes = vec![
            Shape::Clip {
                rect: rect(-10, 250, 100, 100),
            },
            Shape::Rect {
                rect: rect(0, 0, 1, 1),
                color: [1.0; 4],
            },
        ];
        let (batch, _) = batch(shapes, &mut fonts);
        assert_eq!(batch.draws[0].scissor, Some(rect(0, 250, 90, 50)));
    }

    #[test]
    fn a_full_atlas_doubles_and_keeps_every_mask_where_it_was() {
        let mut atlas = Atlas::new();
        let (x, y) = atlas.place(10, 10).unwrap();
        atlas.texels[(y * atlas.size + x) as usize] = 7;
        atlas.place(FIRST_ATLAS - 1, FIRST_ATLAS - 20).unwrap();
        assert_eq!(atlas.size, FIRST_ATLAS);
        let (_, y) = atlas.place(10, 30).unwrap();
        assert_eq!(atlas.size, 2 * FIRST_ATLAS);
        assert!(atlas.resized);
        assert_eq!(atlas.texels[0], 7);
        assert!(y >= FIRST_ATLAS - 20);
    }

    #[test]
    fn an_atlas_at_its_largest_size_reports_that_it_is_full() {
        let mut atlas = Atlas::new();
        atlas.place(LARGEST_ATLAS - 1, LARGEST_ATLAS - 1).unwrap();
        assert_eq!(atlas.size, LARGEST_ATLAS);
        assert!(atlas.place(10, 10).is_err());
    }

    #[test]
    #[ignore = "opens a window for ten seconds"]
    fn paint_draws_every_shape_in_a_window() {
        let mut event_loop = calloop::EventLoop::try_new().unwrap();
        let mut window = crate::wayland::Window::open("una-paint", &event_loop).unwrap();
        let mut painter: Option<(Painter, ImageId)> = None;
        let mut fonts: Option<(u32, Fonts)> = None;
        let start = std::time::Instant::now();
        while start.elapsed() < std::time::Duration::from_secs(10) {
            let wait = std::time::Duration::from_millis(100);
            event_loop.dispatch(Some(wait), &mut window).unwrap();
            let now_ms = start.elapsed().as_millis() as u64;
            if window.frame_due(now_ms) != Some(crate::wayland::Due::Paint) {
                continue;
            }
            let (width, height) = window.begin_frame(now_ms).unwrap();
            let (painter, checkerboard) = painter.get_or_insert_with(|| {
                let mut painter = Painter::new(window.take_gl());
                let pixels: Vec<u8> = (0..32 * 32)
                    .flat_map(|index| {
                        let value = if (index % 32 + index / 32) % 2 == 0 {
                            255
                        } else {
                            0
                        };
                        [value, value, value, 255]
                    })
                    .collect();
                let checkerboard = painter.image(32, 32, &pixels);
                (painter, checkerboard)
            });
            let scale = window.scale();
            if fonts.as_ref().is_none_or(|(at, _)| *at != scale) {
                let px = |size: f32| size * scale as f32 / 120.0;
                fonts = Some((
                    scale,
                    Fonts::load(crate::theme::DEFAULT_FONT, px(14.0), px(18.0)).unwrap(),
                ));
                painter.reset_glyphs();
            }
            let fonts = &mut fonts.as_mut().unwrap().1;
            let size = Size { width, height };
            painter.paint(&every_shape(size, *checkerboard, fonts), size, fonts);
            window.finish_frame().unwrap();
        }
    }

    fn every_shape(size: Size, checkerboard: ImageId, fonts: &Fonts) -> Scene {
        let palette = crate::theme::Palette::default();
        let line = fonts.chrome.cell_height as i32;
        let text = |y: i32, text: &str, face: Face, color: Rgba| Shape::Text {
            at: Point { x: 20, y },
            text: text.to_string(),
            face,
            color,
        };
        let mut scene = Scene::new(Size {
            width: fonts.chrome.cell_width as i32,
            height: line,
        });
        scene.shapes = vec![
            Shape::Rect {
                rect: rect(0, 0, size.width, size.height),
                color: palette.background,
            },
            text(
                20,
                "una paints text, 日本語 and \u{f0156}",
                Face::Chrome,
                palette.foreground,
            ),
            text(20 + line, "bold menu text", Face::MenuBold, palette.accent),
            Shape::Text {
                at: Point {
                    x: 20,
                    y: 20 + 3 * line,
                },
                text: "\u{f0156}".to_string(),
                face: Face::Icon,
                color: palette.red,
            },
            Shape::Rounded {
                rect: rect(20, 140, 160, 60),
                radius: 12,
                fill: palette.lighter_background,
                border: palette.accent,
                border_width: 2,
            },
            Shape::Image {
                image: checkerboard,
                source: rect(0, 0, 32, 32),
                rect: rect(200, 140, 32, 32),
                filter: Filter::Nearest,
            },
            Shape::Image {
                image: checkerboard,
                source: rect(0, 0, 8, 8),
                rect: rect(250, 140, 64, 64),
                filter: Filter::Linear,
            },
            Shape::Gradient {
                rect: rect(440, 140, 120, 80),
                corners: [
                    [1.0; 4],
                    palette.red,
                    [0.0, 0.0, 0.0, 1.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            },
            Shape::Line {
                from: Point { x: 440, y: 240 },
                to: Point { x: 560, y: 300 },
                width: 3,
                color: palette.accent,
            },
            Shape::Clip {
                rect: rect(20, 220, 200, 40),
            },
            Shape::Clip {
                rect: rect(60, 200, 400, 200),
            },
            Shape::Rect {
                rect: rect(0, 0, size.width, size.height),
                color: palette.green,
            },
            Shape::Unclip,
            Shape::Rect {
                rect: rect(0, 250, 400, 4),
                color: palette.yellow,
            },
            Shape::Unclip,
            Shape::Hole {
                rect: rect(340, 140, 80, 80),
            },
            Shape::Rect {
                rect: rect(360, 160, 40, 40),
                color: [1.0, 0.0, 0.0, 0.5],
            },
        ];
        scene
    }
}
