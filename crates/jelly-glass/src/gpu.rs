//! Finds the GPU that drives the built-in panel.

use std::{
    fs,
    path::{Path, PathBuf},
};

use smithay::backend::{
    allocator::gbm::GbmDevice,
    egl::{EGLContext, EGLDisplay},
    renderer::gles::GlesRenderer,
};

use crate::GlassError;

fn read(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().to_owned()
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// The render node of the GPU whose built-in panel is connected, else of the
/// GPU the machine booted with. `sysfs` is `/sys`.
pub fn panel_render_node(sysfs: &Path) -> Option<PathBuf> {
    let drm = sysfs.join("class/drm");
    let entries = names(&drm);
    let is_panel =
        |output: &str| ["eDP", "LVDS", "DSI"].iter().any(|kind| output.starts_with(kind));
    let panel = entries.iter().find_map(|name| {
        let (card, output) = name.split_once('-')?;
        (is_panel(output) && read(&drm.join(name).join("status")) == "connected")
            .then(|| card.to_owned())
    });
    let boot = || {
        entries
            .iter()
            .find(|n| !n.contains('-') && read(&drm.join(n).join("device/boot_vga")) == "1")
    };
    let card = panel.or_else(|| boot().cloned())?;
    let node =
        names(&drm.join(card).join("device/drm")).into_iter().find(|n| n.starts_with("renderD"))?;
    Some(Path::new("/dev/dri").join(node))
}

/// A renderer on `node` without any display, for tests and benchmarks.
pub fn headless_renderer(node: &Path) -> Result<GlesRenderer, GlassError> {
    let failed = |e: &dyn std::fmt::Display| GlassError::Setup(format!("{}: {e}", node.display()));
    let file = fs::File::options().read(true).write(true).open(node).map_err(|e| failed(&e))?;
    let gbm = GbmDevice::new(file).map_err(|e| failed(&e))?;
    // SAFETY: the display keeps the device alive, and the context is used by
    // this renderer only.
    unsafe {
        let display = EGLDisplay::new(gbm).map_err(|e| failed(&e))?;
        let context = EGLContext::new(&display).map_err(|e| failed(&e))?;
        Ok(GlesRenderer::new(context)?)
    }
}
