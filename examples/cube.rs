//! A spinning cube drawn with OpenGL ES on a worker thread into a pool of
//! dmabufs that GBM allocates, shown in a pane beside a column of widgets.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use gbm::{BufferObject, BufferObjectFlags, Device, Format, Modifier};
use glow::HasContext;
use khronos_egl as egl;
use una::{Dmabuf, Length, Plane, Spec, Surface, Waker};

/// The number of buffers the worker draws into in turn.
const POOL: usize = 3;

/// The turn of the cube from one frame to the next, in radians.
const RADIANS_PER_SECOND: f32 = 0.25;

/// The formats tried, in order.
const FORMATS: [Format; 4] = [
    Format::Xrgb8888,
    Format::Argb8888,
    Format::Xbgr8888,
    Format::Abgr8888,
];

const PLATFORM_GBM_KHR: egl::Enum = 0x31D7;
const LINUX_DMA_BUF_EXT: egl::Enum = 0x3270;
const LINUX_DRM_FOURCC_EXT: egl::Attrib = 0x3271;

/// The attributes of each plane of an imported dmabuf: its fd, offset,
/// stride, and the low and high halves of its modifier.
const PLANE_ATTRIBUTES: [[egl::Attrib; 5]; 4] = [
    [0x3272, 0x3273, 0x3274, 0x3443, 0x3444],
    [0x3275, 0x3276, 0x3277, 0x3445, 0x3446],
    [0x3278, 0x3279, 0x327A, 0x3447, 0x3448],
    [0x3440, 0x3441, 0x3442, 0x3449, 0x344A],
];

const VERTEX: &str = "#version 300 es
uniform mat4 mvp;
layout(location = 0) in vec3 position;
layout(location = 1) in vec3 shade;
out vec3 face;
void main() {
    gl_Position = mvp * vec4(position, 1.0);
    face = shade;
}";

const FRAGMENT: &str = "#version 300 es
precision mediump float;
in vec3 face;
out vec4 color;
void main() {
    color = vec4(face, 1.0);
}";

/// What the app asks of the worker.
enum Job {
    Resize(u32, u32),
    Spin(bool),

    /// The compositor asked for the pane's next frame.
    Frame,

    /// The compositor released the buffer with this number.
    Release(u64),
}

fn main() {
    let app = una::App::new("una-cube").unwrap();
    let formats = app.dmabuf_formats().to_vec();
    let (jobs, frames) = spawn_worker(formats, app.waker());
    let mut surface = Surface::new();
    let mut spin = true;
    app.run(|ui| {
        ui.set_title("cube: drawn with OpenGL ES");
        ui.row(|ui| {
            ui.column(|ui| {
                ui.label("A cube drawn with OpenGL ES");
                if ui.toggle("Spin", &mut spin).clicked {
                    let _ = jobs.send(Job::Spin(spin));
                }
            });
            let spec = Spec {
                width: Length::Fill(1),
                height: Length::Fill(1),
                ..Spec::default()
            };
            ui.group(spec, |ui| {
                let pane = ui.surface(&mut surface);
                if pane.resized && pane.size.0 > 0 && pane.size.1 > 0 {
                    let _ = jobs.send(Job::Resize(pane.size.0, pane.size.1));
                }
            });
        });
        while let Ok((number, dmabuf)) = frames.try_recv() {
            let release_jobs = jobs.clone();
            let released = move || _ = release_jobs.send(Job::Release(number));
            if let Err(error) = surface.present_dmabuf(dmabuf, released) {
                eprintln!("cannot show the dmabuf: {error}");
                continue;
            }
            let frame_jobs = jobs.clone();
            surface.on_frame(move || _ = frame_jobs.send(Job::Frame));
        }
    });
}

/// Starts the thread that draws the cube, and returns where to send it
/// jobs and where it sends each buffer it drew, with its number.
fn spawn_worker(formats: Vec<(u32, u64)>, waker: Waker) -> (Sender<Job>, Receiver<(u64, Dmabuf)>) {
    let (jobs, job_queue) = mpsc::channel();
    let (frame_sender, frames) = mpsc::channel();
    std::thread::spawn(move || {
        let gpu = Gpu::open(&formats).unwrap_or_else(|error| {
            eprintln!("{error}");
            std::process::exit(1);
        });
        let mut size = (0, 0);
        let mut spinning = true;

        // a frame is wanted, after a resize, a restart of the spin, or
        // the compositor asking for the pane's next frame
        let mut due = false;
        let mut angle = 0.0;
        let mut last = Instant::now();
        let mut next = 0;
        let mut free: Vec<Target> = Vec::new();
        let mut shown: HashMap<u64, Target> = HashMap::new();
        loop {
            let job = if due && !free.is_empty() {
                None
            } else {
                match job_queue.recv() {
                    Ok(job) => Some(job),
                    Err(_) => return,
                }
            };
            match job {
                Some(Job::Resize(width, height)) => {
                    size = (width, height);
                    for target in free.drain(..) {
                        gpu.free(target);
                    }
                    for _ in 0..POOL {
                        next += 1;
                        free.push(gpu.target(next, width, height));
                    }
                    due = true;
                }
                Some(Job::Spin(on)) => {
                    spinning = on;
                    last = Instant::now();
                    due |= on;
                }
                Some(Job::Frame) => due |= spinning,
                Some(Job::Release(number)) => {
                    let Some(target) = shown.remove(&number) else {
                        continue;
                    };
                    if (target.width, target.height) == size {
                        free.push(target);
                    } else {
                        gpu.free(target);
                    }
                }
                None => {
                    let target = free.pop().expect("a free buffer");
                    let now = Instant::now();
                    if spinning {
                        angle += RADIANS_PER_SECOND * (now - last).as_secs_f32();
                    }
                    last = now;
                    gpu.draw(&target, angle);
                    let number = target.number;
                    let dmabuf = target.dmabuf(gpu.format);
                    shown.insert(number, target);
                    due = false;
                    if frame_sender.send((number, dmabuf)).is_err() {
                        return;
                    }
                    waker.wake();
                }
            }
        }
    });
    (jobs, frames)
}

/// A buffer GBM allocated, and the framebuffer that draws into it.
struct Target {
    number: u64,
    width: u32,
    height: u32,
    buffer: BufferObject<()>,
    image: egl::Image,
    color: glow::Renderbuffer,
    depth: glow::Renderbuffer,
    framebuffer: glow::Framebuffer,
}

impl Target {
    fn dmabuf(&self, format: Format) -> Dmabuf {
        let buffer = &self.buffer;
        let planes = (0..buffer.plane_count() as i32)
            .map(|plane| Plane {
                fd: buffer.fd_for_plane(plane).expect("a plane's fd"),
                offset: buffer.offset(plane),
                stride: buffer.stride_for_plane(plane),
            })
            .collect();
        Dmabuf {
            width: self.width,
            height: self.height,
            format: format as u32,
            modifier: u64::from(buffer.modifier()),
            planes,
        }
    }
}

/// A GBM device and an OpenGL ES context on one GPU.
struct Gpu {
    device: Device<File>,
    format: Format,
    modifiers: Vec<Modifier>,
    egl: egl::Instance<egl::Static>,
    display: egl::Display,
    gl: glow::Context,
    mvp: Option<glow::UniformLocation>,
    image_target: extern "system" fn(u32, *const c_void),
}

impl Gpu {
    /// Opens the first render node that can allocate a buffer in one of
    /// `formats`, the compositor's formats and modifiers.
    fn open(formats: &[(u32, u64)]) -> Result<Gpu, String> {
        let entries = std::fs::read_dir("/dev/dri").map_err(|error| error.to_string())?;
        let mut nodes: Vec<_> = (entries.filter_map(|entry| entry.ok()))
            .map(|entry| entry.path())
            .filter(|path| path.to_string_lossy().contains("renderD"))
            .collect();
        nodes.sort();
        for node in nodes {
            let Ok(file) = OpenOptions::new().read(true).write(true).open(&node) else {
                continue;
            };
            let Ok(device) = Device::new(file) else {
                continue;
            };
            for format in FORMATS {
                let modifiers: Vec<Modifier> = (formats.iter())
                    .filter(|&&(code, _)| code == format as u32)
                    .map(|&(_, modifier)| Modifier::from(modifier))
                    .collect();
                let flags = BufferObjectFlags::RENDERING;
                let made = device.create_buffer_object_with_modifiers2::<()>(
                    16,
                    16,
                    format,
                    modifiers.iter().copied(),
                    flags,
                );
                if made.is_ok() {
                    return Gpu::new(device, format, modifiers);
                }
            }
        }
        Err("no render node can allocate a buffer the compositor accepts".to_string())
    }

    fn new(device: Device<File>, format: Format, modifiers: Vec<Modifier>) -> Result<Gpu, String> {
        let egl = egl::Instance::new(egl::Static);
        let device_ptr = gbm::AsRaw::as_raw(&device) as egl::NativeDisplayType;

        // SAFETY: the pointer is the live gbm_device of `device`, which
        // Gpu holds for as long as it uses the display
        let display =
            unsafe { egl.get_platform_display(PLATFORM_GBM_KHR, device_ptr, &[egl::ATTRIB_NONE]) }
                .map_err(|error| format!("no EGL display for GBM: {error}"))?;
        egl.initialize(display).map_err(|error| error.to_string())?;
        egl.bind_api(egl::OPENGL_ES_API)
            .map_err(|error| error.to_string())?;
        let attributes = [
            egl::RENDERABLE_TYPE,
            egl::OPENGL_ES3_BIT,
            egl::SURFACE_TYPE,
            0,
            egl::NONE,
        ];
        let config = (egl.choose_first_config(display, &attributes))
            .map_err(|error| error.to_string())?
            .ok_or("no EGL config with OpenGL ES 3")?;
        let context = (egl.create_context(
            display,
            config,
            None,
            &[egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE],
        ))
        .map_err(|error| error.to_string())?;
        (egl.make_current(display, None, None, Some(context)))
            .map_err(|error| format!("cannot make a context current without a surface: {error}"))?;

        let load = |name: &str| {
            egl.get_proc_address(name)
                .map_or(std::ptr::null(), |f| f as *const c_void)
        };
        let image_target = egl
            .get_proc_address("glEGLImageTargetRenderbufferStorageOES")
            .ok_or("no glEGLImageTargetRenderbufferStorageOES")?;

        // SAFETY: the context is current on this thread, and the loader
        // returns its functions or null
        let gl = unsafe { glow::Context::from_loader_function(load) };

        // SAFETY: the function eglGetProcAddress returned for this name,
        // whose signature is glEGLImageTargetRenderbufferStorageOES(GLenum
        // target, GLeglImageOES image)
        let image_target = unsafe {
            std::mem::transmute::<extern "system" fn(), extern "system" fn(u32, *const c_void)>(
                image_target,
            )
        };

        // SAFETY: GL calls on the context current on this thread
        let mvp = unsafe {
            let program = link(&gl)?;
            gl.use_program(Some(program));
            let vertices: Vec<u8> = cube().iter().flat_map(|v| v.to_ne_bytes()).collect();
            let array = gl.create_vertex_array()?;
            gl.bind_vertex_array(Some(array));
            let buffer = gl.create_buffer()?;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffer));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &vertices, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, 24, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 3, glow::FLOAT, false, 24, 12);
            gl.enable(glow::DEPTH_TEST);
            gl.clear_color(0.08, 0.08, 0.1, 1.0);
            gl.get_uniform_location(program, "mvp")
        };
        Ok(Gpu {
            device,
            format,
            modifiers,
            egl,
            display,
            gl,
            mvp,
            image_target,
        })
    }

    /// Allocates a buffer of `width` by `height` pixels and a framebuffer
    /// with a depth buffer that draws into it.
    fn target(&self, number: u64, width: u32, height: u32) -> Target {
        let buffer = (self.device)
            .create_buffer_object_with_modifiers2::<()>(
                width,
                height,
                self.format,
                self.modifiers.iter().copied(),
                BufferObjectFlags::RENDERING,
            )
            .expect("GBM allocated this format at this size before");
        let modifier = u64::from(buffer.modifier());
        let mut attributes = vec![
            egl::WIDTH as egl::Attrib,
            width as egl::Attrib,
            egl::HEIGHT as egl::Attrib,
            height as egl::Attrib,
            LINUX_DRM_FOURCC_EXT,
            self.format as egl::Attrib,
        ];
        let planes = 0..buffer.plane_count() as i32;
        let fds: Vec<_> = (planes.clone())
            .map(|plane| buffer.fd_for_plane(plane).expect("a plane's fd"))
            .collect();
        for ((plane, fd), names) in planes.zip(&fds).zip(PLANE_ATTRIBUTES) {
            let values = [
                fd.as_raw_fd() as egl::Attrib,
                buffer.offset(plane) as egl::Attrib,
                buffer.stride_for_plane(plane) as egl::Attrib,
                (modifier & 0xffff_ffff) as egl::Attrib,
                (modifier >> 32) as egl::Attrib,
            ];
            for (name, value) in names.into_iter().zip(values) {
                attributes.extend([name, value]);
            }
        }
        attributes.push(egl::ATTRIB_NONE);

        // SAFETY: EGL takes no context and no client buffer for a dmabuf
        // import, and the null pointers stand for those
        let (no_context, no_buffer) = unsafe {
            (
                egl::Context::from_ptr(egl::NO_CONTEXT),
                egl::ClientBuffer::from_ptr(std::ptr::null_mut()),
            )
        };

        // EGL keeps no fd it imports, so `fds` closes after this
        let image = (self.egl)
            .create_image(
                self.display,
                no_context,
                LINUX_DMA_BUF_EXT,
                no_buffer,
                &attributes,
            )
            .expect("EGL imports a buffer GBM allocated");

        let gl = &self.gl;

        // SAFETY: GL calls on the context current on this thread, with an
        // image that lives as long as the Target
        unsafe {
            let color = gl.create_renderbuffer().expect("a renderbuffer");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(color));
            (self.image_target)(glow::RENDERBUFFER, image.as_ptr());
            let depth = gl.create_renderbuffer().expect("a renderbuffer");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(depth));
            let (w, h) = (width as i32, height as i32);
            gl.renderbuffer_storage(glow::RENDERBUFFER, glow::DEPTH_COMPONENT24, w, h);
            let framebuffer = gl.create_framebuffer().expect("a framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            let attach = |point, renderbuffer| {
                gl.framebuffer_renderbuffer(
                    glow::FRAMEBUFFER,
                    point,
                    glow::RENDERBUFFER,
                    Some(renderbuffer),
                )
            };
            attach(glow::COLOR_ATTACHMENT0, color);
            attach(glow::DEPTH_ATTACHMENT, depth);
            Target {
                number,
                width,
                height,
                buffer,
                image,
                color,
                depth,
                framebuffer,
            }
        }
    }

    /// Draws the cube turned by `angle` into `target` and waits for the
    /// drawing to finish.
    fn draw(&self, target: &Target, angle: f32) {
        let aspect = target.width as f32 / target.height as f32;
        let mvp = mul(
            perspective(aspect),
            mul(rotate_y(angle), rotate_x(0.7 * angle)),
        );
        let gl = &self.gl;

        // SAFETY: GL calls on the context current on this thread, into a
        // framebuffer that `target` keeps alive
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(target.framebuffer));
            gl.viewport(0, 0, target.width as i32, target.height as i32);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.uniform_matrix_4_f32_slice(self.mvp.as_ref(), false, &mvp);
            gl.draw_arrays(glow::TRIANGLES, 0, 36);
            gl.finish();
        }
    }

    fn free(&self, target: Target) {
        // SAFETY: GL calls on the context current on this thread, deleting
        // objects that nothing uses after the Target
        unsafe {
            self.gl.delete_framebuffer(target.framebuffer);
            self.gl.delete_renderbuffer(target.color);
            self.gl.delete_renderbuffer(target.depth);
        }
        let _ = self.egl.destroy_image(self.display, target.image);
    }
}

/// The cube's 36 vertices, each a position and a colour, one colour to a
/// face, each triangle counterclockwise seen from outside.
fn cube() -> Vec<f32> {
    // corner i is at x, y, z = -1 or 1 by bits 0, 1 and 2 of i
    let faces: [([usize; 4], [f32; 3]); 6] = [
        ([1, 3, 7, 5], [0.9, 0.2, 0.2]),
        ([0, 4, 6, 2], [0.2, 0.8, 0.3]),
        ([6, 7, 3, 2], [0.2, 0.4, 0.9]),
        ([0, 1, 5, 4], [0.9, 0.8, 0.2]),
        ([4, 5, 7, 6], [0.8, 0.3, 0.8]),
        ([1, 0, 2, 3], [0.2, 0.8, 0.8]),
    ];
    let mut vertices = Vec::with_capacity(36 * 6);
    for (corners, color) in faces {
        for i in [0, 1, 2, 0, 2, 3] {
            let corner = corners[i];
            let at = |bit: usize| if corner >> bit & 1 == 1 { 1.0 } else { -1.0 };
            vertices.extend([at(0), at(1), at(2)]);
            vertices.extend(color);
        }
    }
    vertices
}

/// A 4x4 matrix, column by column.
type Matrix = [f32; 16];

fn mul(a: Matrix, b: Matrix) -> Matrix {
    let mut product = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            product[column * 4 + row] = (0..4).map(|k| a[k * 4 + row] * b[column * 4 + k]).sum();
        }
    }
    product
}

/// A projection of 45 degrees across the height, with the eye 6 units
/// back from the origin.
fn perspective(aspect: f32) -> Matrix {
    let (near, far) = (1.0, 10.0);
    let f = 1.0 / (std::f32::consts::PI / 8.0).tan();
    let mut projection = [0.0; 16];
    projection[0] = f / aspect;

    // negative, as row 0 of the framebuffer is the buffer's top row
    projection[5] = -f;
    projection[10] = (far + near) / (near - far);
    projection[11] = -1.0;
    projection[14] = 2.0 * far * near / (near - far);
    let mut back = identity();
    back[14] = -6.0;
    mul(projection, back)
}

fn identity() -> Matrix {
    let mut matrix = [0.0; 16];
    matrix[0] = 1.0;
    matrix[5] = 1.0;
    matrix[10] = 1.0;
    matrix[15] = 1.0;
    matrix
}

fn rotate_y(angle: f32) -> Matrix {
    let (s, c) = angle.sin_cos();
    let mut matrix = identity();
    matrix[0] = c;
    matrix[2] = -s;
    matrix[8] = s;
    matrix[10] = c;
    matrix
}

fn rotate_x(angle: f32) -> Matrix {
    let (s, c) = angle.sin_cos();
    let mut matrix = identity();
    matrix[5] = c;
    matrix[6] = s;
    matrix[9] = -s;
    matrix[10] = c;
    matrix
}

/// Compiles and links the cube's shaders.
///
/// # Safety
///
/// `gl`'s context is current on this thread.
unsafe fn link(gl: &glow::Context) -> Result<glow::Program, String> {
    // SAFETY: the caller makes the context current
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [
            (glow::VERTEX_SHADER, VERTEX),
            (glow::FRAGMENT_SHADER, FRAGMENT),
        ] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}
