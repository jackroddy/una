//! A pane shown from a dmabuf: the checkerboard of single pixels from
//! `canvas.rs`, drawn with OpenGL ES on a worker thread into a buffer that
//! GBM allocates on the GPU.
//!
//! `canvas --verify capture.ppm` checks a capture of it.

use std::collections::HashMap;
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::sync::mpsc::{self, Receiver, Sender};

use gbm::{BufferObject, BufferObjectFlags, Device, Format, Modifier};
use glow::HasContext;
use khronos_egl as egl;
use una::{Dmabuf, Length, Plane, Spec, Surface, Waker};

/// The padding around the pane, in pixels, as in `canvas.rs`.
const PAD: i32 = 17;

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
void main() {
    vec2 corner = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
    gl_Position = vec4(corner, 0.0, 1.0);
}";

// white where x + y is even, inside a frame of magenta one pixel wide;
// row 0 of the framebuffer is row 0 of the buffer, its top row
const FRAGMENT: &str = "#version 300 es
precision highp float;
precision highp int;
uniform ivec2 size;
out vec4 color;
void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    if (at.x == 0 || at.y == 0 || at.x == size.x - 1 || at.y == size.y - 1) {
        color = vec4(1.0, 0.0, 1.0, 1.0);
    } else if ((at.x + at.y) % 2 == 0) {
        color = vec4(1.0);
    } else {
        color = vec4(0.0, 0.0, 0.0, 1.0);
    }
}";

/// What the app asks of the worker.
enum Job {
    Draw(u32, u32),

    /// The compositor released the buffer with this number.
    Release(u64),
}

fn main() {
    let app = una::App::new("una-dmabuf").unwrap();
    let formats = app.dmabuf_formats().to_vec();
    let (jobs, frames) = spawn_worker(formats, app.waker());
    let mut surface = Surface::new();
    app.run(|ui| {
        ui.set_title("dmabuf: a checkerboard drawn with OpenGL ES");
        let spec = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad: [PAD; 4],
            ..Spec::default()
        };
        ui.group(spec, |ui| {
            let pane = ui.surface(&mut surface);
            if pane.resized && pane.size.0 > 0 && pane.size.1 > 0 {
                let _ = jobs.send(Job::Draw(pane.size.0, pane.size.1));
            }
        });
        while let Ok((number, dmabuf)) = frames.try_recv() {
            let jobs = jobs.clone();
            let released = move || _ = jobs.send(Job::Release(number));
            if let Err(error) = surface.present_dmabuf(dmabuf, released) {
                eprintln!("cannot show the dmabuf: {error}");
            }
        }
    });
}

/// Starts the thread that draws each buffer, and returns where to send it
/// jobs and where it sends each buffer it drew, with its number.
fn spawn_worker(formats: Vec<(u32, u64)>, waker: Waker) -> (Sender<Job>, Receiver<(u64, Dmabuf)>) {
    let (jobs, job_queue) = mpsc::channel();
    let (frame_sender, frames) = mpsc::channel();
    std::thread::spawn(move || {
        let gpu = Gpu::open(&formats).unwrap_or_else(|error| {
            eprintln!("{error}");
            std::process::exit(1);
        });

        // each buffer stays allocated until the compositor releases it
        let mut drawn: HashMap<u64, BufferObject<()>> = HashMap::new();
        let mut next = 0;
        for job in job_queue {
            match job {
                Job::Draw(width, height) => {
                    let (buffer, dmabuf) = gpu.draw(width, height);
                    next += 1;
                    drawn.insert(next, buffer);
                    if frame_sender.send((next, dmabuf)).is_err() {
                        return;
                    }
                    waker.wake();
                }
                Job::Release(number) => _ = drawn.remove(&number),
            }
        }
    });
    (jobs, frames)
}

/// A GBM device and an OpenGL ES context on one GPU.
struct Gpu {
    device: Device<File>,
    format: Format,
    modifiers: Vec<Modifier>,
    egl: egl::Instance<egl::Static>,
    display: egl::Display,
    gl: glow::Context,
    program: glow::Program,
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
        let program = unsafe { link(&gl)? };
        Ok(Gpu {
            device,
            format,
            modifiers,
            egl,
            display,
            gl,
            program,
            image_target,
        })
    }

    /// Allocates a buffer of `width` by `height` pixels, draws the
    /// checkerboard into it and waits for the drawing to finish.
    fn draw(&self, width: u32, height: u32) -> (BufferObject<()>, Dmabuf) {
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
        let planes: Vec<Plane> = (0..buffer.plane_count() as i32)
            .map(|plane| Plane {
                fd: buffer.fd_for_plane(plane).expect("a plane's fd"),
                offset: buffer.offset(plane),
                stride: buffer.stride_for_plane(plane),
            })
            .collect();

        let mut attributes = vec![
            egl::WIDTH as egl::Attrib,
            width as egl::Attrib,
            egl::HEIGHT as egl::Attrib,
            height as egl::Attrib,
            LINUX_DRM_FOURCC_EXT,
            self.format as egl::Attrib,
        ];
        for (plane, names) in planes.iter().zip(PLANE_ATTRIBUTES) {
            let values = [
                plane.fd.as_raw_fd() as egl::Attrib,
                plane.offset as egl::Attrib,
                plane.stride as egl::Attrib,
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
        // image that lives until the end of the block
        unsafe {
            let renderbuffer = gl.create_renderbuffer().expect("a renderbuffer");
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(renderbuffer));
            (self.image_target)(glow::RENDERBUFFER, image.as_ptr());
            let framebuffer = gl.create_framebuffer().expect("a framebuffer");
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(renderbuffer),
            );
            gl.viewport(0, 0, width as i32, height as i32);
            gl.use_program(Some(self.program));
            let size = gl.get_uniform_location(self.program, "size");
            gl.uniform_2_i32(size.as_ref(), width as i32, height as i32);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.finish();
            gl.delete_framebuffer(framebuffer);
            gl.delete_renderbuffer(renderbuffer);
        }
        let _ = self.egl.destroy_image(self.display, image);

        let dmabuf = Dmabuf {
            width,
            height,
            format: self.format as u32,
            modifier,
            planes,
        };
        (buffer, dmabuf)
    }
}

/// Compiles and links the checkerboard's shaders.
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
