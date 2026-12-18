//! The first console's picture in the main window.
//!
//! # Two routes, depending on the renderer
//!
//! ```text
//!  software renderer:  framebuffers (CPU) ─ upload ─→ egui textures ─ screens ─→ window
//!                      (xBRZ, if on, runs inside to_image)
//!
//!  OpenGL renderer:    core's GL texture ─ screens (paint callback) ─→ window
//!                      2D layer ─ filter_gl_2d: read back 256x192, xBRZ on
//!                      the CPU, upload ─→ shader blends it over the 3D
//! ```

use crate::app::*;

fn touch_id(ctx: &egui::Context) -> egui::Id {
    egui::Id::unique(("ds-touch", ctx.viewport_id()))
}

pub(super) fn register_touch(ui: &egui::Ui, bottom: Option<Rect>) {
    if let Some(rect) = bottom {
        ui.interact(rect, touch_id(ui.ctx()), egui::Sense::click_and_drag());
    }
}

/// Read the current press against the previous layout, before drawing this frame.
/// A drag that began on a floating window belongs to that window until release.
pub(super) fn screen_touch(ctx: &egui::Context, rotation: Rotation) -> Option<(u16, u16)> {
    let screen = ctx.read_response(touch_id(ctx))?;
    if !screen.is_pointer_button_down_on()
        || !screen.contains_pointer()
        || !ctx.input(|i| i.pointer.primary_down())
    {
        return None;
    }
    touch_coords(screen.rect, screen.interact_pointer_pos()?, rotation)
}

impl MelonEgui {
    /// The pointer on the bottom screen in touchscreen coordinates, or `None`
    /// when the stylus is not down on it. Uses last repaint's screen rectangle.
    pub(crate) fn sample_touch(&self, ctx: &egui::Context) -> Option<(u16, u16)> {
        screen_touch(ctx, self.view.rotation)
    }

    /// Move the newly drawn frame to the GPU (called after frames ran).
    pub(crate) fn upload(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.gl_output().is_some() {
            self.filter_gl_2d(frame);
            // `ScreenSizing::Auto` cannot inspect a GPU texture cheaply, so
            // under OpenGL both screens count as live.
            self.screens_live = [true, true];
            return;
        }
        // Copied out under the lock, so the console's thread is held for a
        // memcpy rather than for the conversion.
        let copy = |emu: &mut Emu| {
            emu.nds.framebuffers().map(|(top, bottom)| [top.to_vec(), bottom.to_vec()])
        };
        let Some(screens) = self.with_emu(copy).flatten() else {
            return;
        };
        // What `ScreenSizing::Auto` decides on: an all-black screen is unused.
        self.screens_live = screens.each_ref().map(|screen| crate::emu::has_picture(screen));
        // xBRZ takes longer than a frame; on this thread it would hold the
        // console back (see `crate::ui::screen_worker`). Without it the
        // conversion is a copy, done here so the picture is not a frame late.
        if self.video.upscale != crate::upscale::Method::None {
            self.screen_worker.submit(screens, self.video.upscale, self.video.upscale_factor());
            if let Some(images) = self.screen_worker.take() {
                crate::ui::layout::upload_images(
                    ctx,
                    &mut self.textures,
                    ["ds-top", "ds-bottom"],
                    images,
                    &self.view,
                );
            }
            return;
        }
        upload_screens(
            ctx,
            &mut self.textures,
            ["ds-top", "ds-bottom"],
            [&screens[0], &screens[1]],
            &self.video,
            &self.view,
        );
    }

    /// Run the real xBRZ over the OpenGL renderer's 2D content.
    ///
    /// The 2D layers live at 256x192 whatever the internal resolution, so only
    /// one texel per DS pixel is read back (196 KB a screen), filtered on the
    /// CPU exactly as the software route does, and handed back to the shader.
    /// The 3D never makes the trip and keeps every pixel the GPU drew. See
    /// [`crate::gl_screen::capture`].
    fn filter_gl_2d(&mut self, frame: &eframe::Frame) {
        let Some(screen) = self.gl_screen.clone() else { return };
        let Some(gl) = frame.gl() else { return };
        let Some(output) = self.gl_output() else { return };

        if self.video.upscale == crate::upscale::Method::None || !screen.can_filter() {
            // So switching the filter off cannot leave one more filtered frame.
            screen.invalidate_filtered();
            return;
        }

        let (method, factor) = (self.video.upscale, self.video.upscale_factor());
        for layer in 0..2u32 {
            let Some(rgba) = screen.read_ds_pixels(gl, output.texture, layer) else { continue };
            let (filtered, width, height) = crate::upscale::upscale(
                rgba,
                crate::gl_screen::DS_WIDTH as usize,
                crate::gl_screen::DS_HEIGHT as usize,
                method,
                factor,
            );
            screen.write_filtered(gl, layer, &filtered, width as u32, height as u32);
        }
    }

    /// The OpenGL renderer's output texture, if it is the one installed. Only
    /// asked under an OpenGL setting, whose frames run on this thread: the
    /// software renderer's thread is never waited for just to learn it is not.
    fn gl_output(&self) -> Option<melon_core_api::GlOutput> {
        if !self.video.renderer.is_gl() {
            return None;
        }
        self.with_emu(|emu| emu.nds.gl_output()).flatten()
    }

    /// Lay the screens out in `area` and paint them, remembering where the
    /// bottom one landed for the next repaint's touch mapping.
    pub(crate) fn screens(&mut self, ui: &mut egui::Ui, area: Rect) {
        let placed = view::layout(area, &self.resolved_view());
        register_touch(ui, placed.bottom);

        // OpenGL: the picture is a texture in eframe's own GL context, drawn
        // by a callback inside egui's painter.
        if let Some(output) = self.gl_output()
            && let Some(screen) = self.gl_screen.clone()
        {
            let filter =
                if self.view.filtering { eframe::glow::LINEAR } else { eframe::glow::NEAREST };
            let smooth = self.video.upscale == crate::upscale::Method::Xbrz;
            for (rect, layer) in [(placed.top, 0.0f32), (placed.bottom, 1.0f32)] {
                let Some(rect) = rect else { continue };
                let screen = screen.clone();
                let callback = egui_glow::CallbackFn::new(move |_info, painter| {
                    // egui_glow has set the GL viewport to `rect` already.
                    screen.paint(painter.gl(), output.texture, FULL_CLIP, layer, filter, smooth);
                });
                ui.painter()
                    .add(egui::PaintCallback { rect, callback: std::sync::Arc::new(callback) });
            }
            return;
        }

        if let Some(textures) = &self.textures {
            paint_screens(ui.painter(), &placed, textures, self.view.rotation);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_press_and_drag_never_reach_the_screen() {
        let ctx = egui::Context::default();
        let covered = pos2(60.0, 60.0);
        let exposed = pos2(180.0, 60.0);
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let frame = |events| {
            let mut touch = None;
            let input = egui::RawInput { events, ..Default::default() };
            let mut output = ctx.run_ui(input, |ui| {
                touch = screen_touch(&ctx, Rotation::None);
                register_touch(ui, Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(256.0, 192.0))));
                egui::Window::new("Settings").auto_sized().fixed_pos(pos2(10.0, 10.0)).show(
                    &ctx,
                    |ui| {
                        ui.allocate_space(egui::vec2(90.0, 80.0));
                    },
                );
            });
            output.textures_delta.clear();
            touch
        };
        frame(vec![]);
        frame(vec![egui::Event::PointerMoved(covered)]);
        assert_eq!(frame(vec![press(covered, true)]), None);
        assert_eq!(frame(vec![egui::Event::PointerMoved(exposed)]), None);
        frame(vec![press(exposed, false)]);
        assert_eq!(frame(vec![press(exposed, true)]), Some((180, 60)));
        assert_eq!(frame(vec![egui::Event::PointerMoved(pos2(192.0, 85.0))]), Some((192, 85)));
        assert_eq!(frame(vec![egui::Event::PointerMoved(covered)]), None);
        assert_eq!(frame(vec![press(covered, false)]), None);
    }
}
