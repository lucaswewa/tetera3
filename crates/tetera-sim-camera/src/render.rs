//! A frame's drawing, from what it sees to its raw counts: on the GPU where a [`Renderer`]
//! draws it, and otherwise on the CPU, by [`raw`], its twin (ADR-0016).

use crate::field::{Framing, Scene, field};
use crate::sensor::{Exposure, SensorModel, expose};
use std::fmt;
use tetera_core::Result;
use tetera_core::frame::BayerPattern;

/// How a frame is exposed and read out: the sensor, the exposure, its mosaic, and where its
/// noise comes from.
#[derive(Debug, Clone, Copy)]
pub struct Shot<'a> {
    /// The sensor's physics.
    pub model: &'a SensorModel,
    /// How long, at what gain and bit depth, binned how.
    pub exposure: Exposure,
    /// The mosaic, from the frame's first pixel.
    pub pattern: BayerPattern,
    /// The seed of its noise and fixed pattern.
    pub seed: u64,
    /// The frame's number, which its noise comes from too.
    pub frame: u64,
}

/// What draws the camera's frames off the CPU: the GPU's, from P1.22. The camera asks
/// [`crate::gpu::renderer`] for one as it is made, and draws each frame with it, or with
/// [`raw`] where it has none or it draws none.
pub trait Renderer: Send + Sync + fmt::Debug {
    /// Its name, for people and the logs.
    fn name(&self) -> &str;

    /// The raw frame `shot` makes of `scene` through `framing`, row by row, if it draws it:
    /// `None` leaves it to the CPU. Within a stated bound of [`raw`]'s.
    fn raw(
        &self,
        scene: &Scene<'_>,
        framing: &Framing,
        shot: &Shot<'_>,
    ) -> Option<Result<Vec<u16>>>;
}

/// The raw frame `shot` makes of `scene` through `framing`, row by row, on the CPU: the
/// field, then the sensor's exposure of it.
pub fn raw(scene: &Scene<'_>, framing: &Framing, shot: &Shot<'_>) -> Result<Vec<u16>> {
    let field = field(scene, framing)?;
    expose(
        &field,
        shot.model,
        &shot.exposure,
        shot.pattern,
        shot.seed,
        shot.frame,
        framing.first,
    )
}

/// The raw frame, drawn by `renderer` if it draws it, and otherwise on the CPU.
pub fn drawn(
    renderer: Option<&dyn Renderer>,
    scene: &Scene<'_>,
    framing: &Framing,
    shot: &Shot<'_>,
) -> Result<Vec<u16>> {
    if let Some(r) = renderer
        && let Some(drawn) = r.raw(scene, framing, shot)
    {
        return drawn.map_err(|e| e.context(format!("drawing a frame with {}", r.name())));
    }
    raw(scene, framing, shot)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::field::Motion;
    use crate::light::Light;
    use crate::optics::Optics;
    use std::time::Duration;
    use tetera_core::{Error, PointUm};

    /// A renderer that draws every frame as one count, or fails, or draws none.
    #[derive(Debug)]
    struct Flat(Option<bool>);

    impl Renderer for Flat {
        fn name(&self) -> &str {
            "flat"
        }

        fn raw(&self, _: &Scene<'_>, f: &Framing, _: &Shot<'_>) -> Option<Result<Vec<u16>>> {
            self.0.map(|fine| {
                if fine {
                    Ok(vec![7; (f.width * f.height) as usize])
                } else {
                    Err(Error::hardware("the GPU fell over"))
                }
            })
        }
    }

    #[test]
    fn a_renderer_draws_what_it_draws_and_the_cpu_the_rest() {
        let scene = Scene {
            specimen: None,
            optics: Optics::default(),
            light: Light::default(),
            focus: 0.0,
            motion: Motion::STILL,
            dust: &[],
        };
        let framing = Framing::whole(PointUm::new(0.0, 0.0), (16, 8), 2.4);
        let model = SensorModel::default();
        let shot = Shot {
            model: &model,
            exposure: Exposure {
                time: Duration::from_millis(1),
                gain: 1.0,
                bits: 12,
                binning: (1, 1),
                averaged: 1,
            },
            pattern: BayerPattern::Rggb,
            seed: 3,
            frame: 0,
        };
        let cpu = raw(&scene, &framing, &shot).unwrap();
        assert_eq!(drawn(None, &scene, &framing, &shot).unwrap(), cpu);
        assert_eq!(
            drawn(Some(&Flat(None)), &scene, &framing, &shot).unwrap(),
            cpu,
            "one that draws none leaves it to the CPU"
        );
        assert_eq!(
            drawn(Some(&Flat(Some(true))), &scene, &framing, &shot).unwrap(),
            vec![7; 128]
        );
        let failed = drawn(Some(&Flat(Some(false))), &scene, &framing, &shot).unwrap_err();
        assert!(failed.to_string().contains("flat"), "{failed}");
    }
}
