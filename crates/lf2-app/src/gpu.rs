//! Drawing with a graphics card.
//!
//! Every scene is recorded as commands first. Normally the software rasterizer draws them into
//! `Lf2App::sw`. A host with a suitable GPU takes that work over:
//!
//! 1. [`Lf2App::begin_gpu_self_test`] prepares a test picture. The host draws it as described
//!    below, reads it back and compares it with the bytes it got. Every pixel has to match.
//! 2. [`Lf2App::set_gpu_drawing`] switches the game over, or back at any time, which includes the
//!    moment the GPU fails: the current picture is available either way without drawing the scene
//!    again.
//! 3. For each new picture, the host takes [`Lf2App::gpu_picture`], uploads what
//!    [`Lf2App::next_gpu_page`] returns until there is nothing left, and runs the compose shader.
//!    A picture too complex for the GPU data is `None`; the host then shows
//!    [`Lf2App::software_picture`] and stays ready for the next one.

use crate::engine::Lf2App;
use lf2_render::compose::self_test_scene;
use lf2_render::{ComposeStats, FrameComposer, PageUpload, Software794x550Renderer, TextureCache};

/// GPU bookkeeping owned by [`Lf2App`].
#[derive(Default)]
pub(crate) struct GpuState {
    composer: Option<FrameComposer>,
    /// Why the last picture could not be prepared for the GPU.
    problem: Option<&'static str>,
    self_test: Option<Box<SelfTest>>,
    /// The commands of the current picture were not drawn into `Lf2App::sw`.
    software_is_behind: bool,
}

struct SelfTest {
    composer: FrameComposer,
    textures: TextureCache,
    expected: Software794x550Renderer,
}

impl Lf2App {
    /// Lets the host draw on its GPU, or goes back to the software rasterizer. Turning it on again
    /// starts with an empty atlas, as needed after the GPU lost its memory.
    pub fn set_gpu_drawing(&mut self, enabled: bool) {
        self.gpu.self_test = None;
        self.gpu.problem = None;
        self.gpu.composer = enabled.then(FrameComposer::default);
        self.draw_recorded();
    }

    /// Prepares the test picture and returns the RGBA8 bytes the GPU has to produce. Until
    /// [`Self::set_gpu_drawing`] is called, the other functions hand out the test picture.
    pub fn begin_gpu_self_test(&mut self) -> &[u8] {
        let (textures, commands) = self_test_scene();
        let mut expected = Software794x550Renderer::new();
        expected.execute_commands(&commands, &textures);
        let mut composer = FrameComposer::default();
        self.gpu.problem = composer.compose(&commands, &textures).err();
        let test = self.gpu.self_test.insert(Box::new(SelfTest {
            composer,
            textures,
            expected,
        }));
        test.expected.as_rgba_bytes()
    }

    /// The current picture for the compose shader. `None` if the software rasterizer has it.
    pub fn gpu_picture(&self) -> Option<&FrameComposer> {
        let composer = match &self.gpu.self_test {
            Some(test) => Some(&test.composer),
            None => self.gpu.composer.as_ref(),
        };
        composer.filter(|_| self.gpu.problem.is_none())
    }

    /// Texels to copy into the atlas before drawing [`Self::gpu_picture`].
    pub fn next_gpu_page(&mut self) -> Option<PageUpload<'_>> {
        if let Some(test) = &mut self.gpu.self_test {
            return test.composer.next_page(&test.textures);
        }
        let composer = self.gpu.composer.as_mut()?;
        composer.next_page(&self.renderer.cache)
    }

    /// Why the current picture is not drawn by the GPU although it was asked to.
    pub fn gpu_problem(&self) -> Option<&'static str> {
        self.gpu.problem
    }

    pub fn gpu_stats(&self) -> Option<ComposeStats> {
        self.gpu.composer.as_ref().map(FrameComposer::stats)
    }

    /// The current picture as drawn by the software rasterizer, which may have to do it now.
    pub fn software_picture(&mut self) -> &Software794x550Renderer {
        if std::mem::take(&mut self.gpu.software_is_behind) {
            self.renderer.render_to_software(&mut self.sw);
        }
        &self.sw
    }

    /// Draws the recorded scene, or prepares it for the GPU.
    pub(crate) fn draw_recorded(&mut self) {
        self.gpu.software_is_behind = true;
        self.gpu.problem = match &mut self.gpu.composer {
            Some(composer) => self.renderer.render_to_gpu(composer).err(),
            None => None,
        };
        if self.gpu.composer.is_none() || self.gpu.problem.is_some() {
            self.software_picture();
        }
    }
}
