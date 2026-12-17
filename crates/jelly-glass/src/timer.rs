//! How long the GPU works on a frame.

use std::{collections::VecDeque, ffi::CStr, time::Duration};

use smithay::backend::renderer::gles::{
    GlesRenderer,
    ffi::{self, types::*},
};

/// Frames whose time is not known yet. More than that and some go unmeasured.
const MOST: usize = 4;

pub struct GpuTimer {
    free: Vec<GLuint>,
    waiting: VecDeque<GLuint>,
    running: Option<GLuint>,
}

impl GpuTimer {
    /// `None` if the GPU cannot measure time.
    pub fn new(renderer: &mut GlesRenderer) -> Option<GpuTimer> {
        let free = renderer.with_context(|gl| unsafe {
            let names = gl.GetString(ffi::EXTENSIONS);
            if names.is_null() {
                return None;
            }
            let names = CStr::from_ptr(names.cast()).to_string_lossy();
            names.contains("GL_EXT_disjoint_timer_query").then(|| {
                let mut queries = vec![0; MOST];
                gl.GenQueries(MOST as GLsizei, queries.as_mut_ptr());
                queries
            })
        });
        let free = free.ok().flatten()?;
        Some(GpuTimer { free, waiting: VecDeque::new(), running: None })
    }

    pub fn begin(&mut self, renderer: &mut GlesRenderer) {
        self.running = self.free.pop();
        if let Some(query) = self.running {
            let _ =
                renderer.with_context(|gl| unsafe { gl.BeginQuery(ffi::TIME_ELAPSED_EXT, query) });
        }
    }

    /// Returns the times of earlier frames that are known by now. Never waits
    /// for the GPU.
    pub fn end(&mut self, renderer: &mut GlesRenderer) -> Vec<Duration> {
        let (waiting, free) = (&mut self.waiting, &mut self.free);
        let running = self.running.take();
        let times = renderer.with_context(|gl| unsafe {
            if let Some(query) = running {
                gl.EndQuery(ffi::TIME_ELAPSED_EXT);
                // Else the end is only noted when the next frame is sent, and
                // the time between frames counts as work.
                gl.Flush();
                waiting.push_back(query);
            }
            let mut times = Vec::new();
            while let Some(query) = waiting.front() {
                let (mut ready, mut time) = (0, 0);
                gl.GetQueryObjectuiv(*query, ffi::QUERY_RESULT_AVAILABLE, &mut ready);
                if ready == 0 {
                    break;
                }
                gl.GetQueryObjectui64vEXT(*query, ffi::QUERY_RESULT, &mut time);
                times.push(Duration::from_nanos(time));
                free.extend(waiting.pop_front());
            }
            times
        });
        times.unwrap_or_default()
    }
}
