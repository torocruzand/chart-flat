//! Frame helpers shared by the animation examples: render keyframes of a
//! transition with reused buffers and lay them out as a frame strip.

use std::error::Error;

use chart_flat::svg_flat::{Pixmap, RasterOptions, Rasterizer, VectorScene};
use chart_flat::{AnimationState, Chart, ChartState, Easing};

/// Linear progress of the keyframes in a strip.
pub const KEYFRAMES: [f32; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];

/// Reusable frame buffers: one scene, one rasterizer, one pixmap.
#[derive(Debug)]
pub struct Frames {
    scene: VectorScene,
    rasterizer: Rasterizer,
    pixmap: Pixmap,
}

impl Frames {
    /// Empty buffers; they grow on the first frame and are reused after.
    pub fn new() -> Self {
        Frames {
            scene: VectorScene::default(),
            rasterizer: Rasterizer::new(),
            pixmap: Pixmap::empty(),
        }
    }

    /// Draws `state` on `chart` into the reused buffers.
    pub fn draw(&mut self, chart: &Chart, state: &ChartState) -> Result<&Pixmap, Box<dyn Error>> {
        chart.render_state_into(state, &mut self.scene)?;
        self.rasterizer
            .render_into(&self.scene, &mut self.pixmap, &RasterOptions::default())?;
        Ok(&self.pixmap)
    }

    /// The frames of `from → to` with `easing` at each of [`KEYFRAMES`].
    pub fn keyframes(
        &mut self,
        chart: &Chart,
        from: &ChartState,
        to: &ChartState,
        easing: Easing,
    ) -> Result<Vec<Pixmap>, Box<dyn Error>> {
        let mut out = Vec::with_capacity(KEYFRAMES.len());
        for t in KEYFRAMES {
            let mut anim = AnimationState::new(from.clone(), to.clone(), 1.0, easing);
            anim.advance(t);
            out.push(self.draw(chart, anim.state())?.clone());
        }
        Ok(out)
    }
}

/// `frames` side by side, left to right, in one image (all frames must
/// have the first one's size).
pub fn strip(frames: &[Pixmap]) -> Option<Pixmap> {
    let first = frames.first()?;
    let (w, h) = (first.width() as usize, first.height() as usize);
    let n = frames.len();
    let mut data = vec![0u8; w * n * h * 4];
    for (k, f) in frames.iter().enumerate() {
        if (f.width() as usize, f.height() as usize) != (w, h) {
            return None;
        }
        for (y, row) in f.data().chunks_exact(w * 4).enumerate() {
            let start = (y * w * n + k * w) * 4;
            data.get_mut(start..start + w * 4)?.copy_from_slice(row);
        }
    }
    Pixmap::from_rgba(u32::try_from(w * n).ok()?, u32::try_from(h).ok()?, data)
}

/// `rows` of equal-width strips stacked top to bottom.
pub fn sheet(rows: &[Pixmap]) -> Option<Pixmap> {
    let w = rows.first()?.width();
    let mut data = Vec::new();
    let mut h = 0u32;
    for r in rows {
        if r.width() != w {
            return None;
        }
        data.extend_from_slice(r.data());
        h += r.height();
    }
    Pixmap::from_rgba(w, h, data)
}
