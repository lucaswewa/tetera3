//! The simulation's panel, as the Settings tab draws it (P1.28): the slide, the camera's
//! noise and the faults, each section only for a device that is the simulator's, as
//! microscope's simulated camera's panel had its sample's settings.
//!
//! A picture is uploaded to `sample_image`, which no panel's element can do: the Settings
//! tab adds its own control for it, beside the panel's.

use crate::faults::Fault;
use crate::slide::{PictureInfo, SampleType};
use crate::thing::{
    BLOB_DENSITY, CLEAR, COLOUR, INJECT, LOAD_SAMPLE, NOISE_LEVEL, REMOVE_SAMPLE, REPEATING,
    SAMPLE_IMAGE_LAYOUT, SAMPLE_IMAGE_SCALE, SAMPLE_LOADED, SAMPLE_TYPE, Simulated, TISSUE_EOSIN,
    TISSUE_HAEMATOXYLIN, TISSUE_NUCLEI,
};
use serde_json::json;
use tetera_api_core::{names, units};
use tetera_ext_api::ui::{
    Button, Condition, Element, Group, Help, Input, Number, Panel, Select, TextField, Toggle,
};
use tetera_sim_camera::camera::MOST_NOISE;
use tetera_sim_sample::blobs::MOST_DENSITY;
use tetera_sim_sample::slide::MOST_PICTURE_PIXEL;
use tetera_sim_sample::{LEAST_PIXEL, Stain};

/// How many frames the panel's button drops.
pub(crate) const PANEL_DROPS: u64 = 10;

/// The panel, for a simulation of the devices `simulated` says, with `picture` on the slide
/// if there is one.
pub(crate) fn panel(simulated: Simulated, picture: Option<&PictureInfo>) -> Panel {
    let mut elements: Vec<Element> = vec![
        Help::new(
            "The simulated instrument: what lies on the slide, and faults on demand. Changes \
             show from the camera's next frame, and none is kept: the simulated devices' own \
             settings say how they start.",
        )
        .into(),
    ];
    if simulated.camera {
        elements.push(Group::section("Sample", sample(picture)).into());
        let noise = Number::new(NOISE_LEVEL, "Noise")
            .range(0.0, f64::from(MOST_NOISE))
            .step(0.1)
            .help("A factor on the sensor's model's noise: 0 for none but the light's own.");
        elements.push(Group::section("Camera", vec![noise.into()]).into());
    }
    elements.push(Group::section("Faults", faults(simulated)).into());
    Panel::new(elements)
}

/// `element`, shown while `sample_type` is `kind`.
fn when_kind(kind: SampleType, element: impl Into<Element>) -> Element {
    element
        .into()
        .when(Condition::equals(SAMPLE_TYPE, kind.name()))
}

/// The slide's section: the kind, each kind's settings while it lies on the slide, and the
/// buttons that take it off the stage and put it back.
fn sample(picture: Option<&PictureInfo>) -> Vec<Element> {
    let kinds = [
        ("Blobs", SampleType::Blobs.name()),
        ("Tissue", SampleType::Tissue.name()),
        ("Picture", SampleType::Image.name()),
        ("Clear glass", SampleType::Glass.name()),
        ("Stage micrometer", SampleType::Micrometer.name()),
        ("Colour chart", SampleType::ColourChart.name()),
    ];
    let shown = match picture {
        Some(p) => {
            let name = p
                .name
                .as_deref()
                .unwrap_or("The picture the camera started with");
            format!("{name}: {} × {} pixels.", p.width, p.height)
        }
        None => "No picture has been uploaded yet.".to_owned(),
    };
    let most = f64::from(Stain::MOST);
    vec![
        Select::new(SAMPLE_TYPE, "Sample", kinds)
            .help("What lies on the slide. Each kind keeps its own settings.")
            .into(),
        when_kind(
            SampleType::Blobs,
            Number::new(BLOB_DENSITY, "Blobs per mm²").range(0.0, MOST_DENSITY),
        ),
        when_kind(
            SampleType::Blobs,
            TextField::new(COLOUR, "Blob colours")
                .help("HTML hex colours, separated by semicolons: #965aaa; #d278a0"),
        ),
        when_kind(
            SampleType::Blobs,
            Toggle::new(REPEATING, "Repeating blobs").help("Whether they repeat every 2 mm."),
        ),
        when_kind(
            SampleType::Tissue,
            Number::new(TISSUE_NUCLEI, "Nuclei")
                .range(0.0, most)
                .step(0.1)
                .help("How likely a nucleus is, as a factor on the model's: 0 for none."),
        ),
        when_kind(
            SampleType::Tissue,
            Number::new(TISSUE_HAEMATOXYLIN, "Haematoxylin")
                .range(0.0, most)
                .step(0.1)
                .help("The nuclei's darkness, as a factor on the model's."),
        ),
        when_kind(
            SampleType::Tissue,
            Number::new(TISSUE_EOSIN, "Eosin")
                .range(0.0, most)
                .step(0.1)
                .help("The cytoplasm's pink, as a factor on the model's."),
        ),
        when_kind(SampleType::Image, Help::new(shown.as_str())),
        when_kind(
            SampleType::Image,
            Number::new(SAMPLE_IMAGE_SCALE, "Picture's pixel")
                .unit(units::UM)
                .range(LEAST_PIXEL, MOST_PICTURE_PIXEL)
                .help("The side of the picture's pixels on the slide."),
        ),
        when_kind(
            SampleType::Image,
            Select::new(
                SAMPLE_IMAGE_LAYOUT,
                "Picture's layout",
                [
                    ("Repeated across the slide", "repeat"),
                    ("Once, on clear glass", "once"),
                ],
            ),
        ),
        Element::from(Button::new(REMOVE_SAMPLE, "Remove sample"))
            .when(Condition::equals(SAMPLE_LOADED, true)),
        Element::from(Button::new(LOAD_SAMPLE, "Load sample").secondary())
            .when(Condition::equals(SAMPLE_LOADED, false)),
    ]
}

/// The button that injects `fault`, labelled `label`.
fn inject(fault: Fault, label: &str) -> Element {
    let input = match fault {
        Fault::CameraDropFrames => json!({"fault": fault.name(), "frames": PANEL_DROPS}),
        _ => json!({"fault": fault.name()}),
    };
    Button::new(INJECT, label).input(input).secondary().into()
}

/// The faults' section: each device's, if it is the simulator's, and what clears them.
fn faults(simulated: Simulated) -> Vec<Element> {
    let mut elements: Vec<Element> = vec![
        Help::new(
            "Each comes at once, or with the stage's next move. Clearing reconnects what has \
             gone and resumes a stalled camera; a stage in alarm stays so until it is homed.",
        )
        .into(),
    ];
    if simulated.stage {
        let stage = vec![
            inject(Fault::StageStall, "Stall its next move"),
            inject(Fault::StageRefuseMove, "Refuse its next move"),
            inject(Fault::StageSoftLimit, "Soft limit on its next move"),
            inject(Fault::StageHardLimit, "Hit a hard limit"),
            inject(Fault::StageDisconnect, "Disconnect it"),
            inject(Fault::StageReconnect, "Reconnect it"),
        ];
        elements.push(Group::row(stage).title("Stage").into());
    }
    if simulated.camera {
        let camera = vec![
            inject(Fault::CameraStall, "Stall its stream"),
            inject(Fault::CameraResume, "Resume its stream"),
            inject(
                Fault::CameraDropFrames,
                &format!("Drop {PANEL_DROPS} frames"),
            ),
            inject(Fault::CameraDisconnect, "Disconnect it"),
            inject(Fault::CameraReconnect, "Reconnect it"),
        ];
        elements.push(Group::row(camera).title("Camera").into());
    }
    let mut clearing = vec![Element::from(Button::new(CLEAR, "Clear the faults"))];
    if simulated.stage {
        let home = Button::new("home", "Home the stage")
            .on(names::STAGE)
            .confirm("The stage moves to its home. Home it?")
            .secondary();
        clearing.push(home.into());
    }
    elements.push(Group::row(clearing).into());
    elements
}

#[cfg(test)]
mod tests {
    use super::*;
    use tetera_ext_api::ui::{Affordance, AffordanceKind};

    const BOTH: Simulated = Simulated {
        stage: true,
        camera: true,
    };

    fn named(panel: &Panel, kind: AffordanceKind) -> Vec<String> {
        let affordances: Vec<Affordance> = panel.affordances();
        (affordances.into_iter())
            .filter(|a| a.kind == kind && a.thing.is_none())
            .map(|a| a.name)
            .collect()
    }

    #[test]
    fn the_panel_is_sound_for_every_simulation() {
        for simulated in [
            BOTH,
            Simulated {
                stage: true,
                camera: false,
            },
            Simulated {
                stage: false,
                camera: true,
            },
        ] {
            let panel = panel(simulated, None);
            panel.check().unwrap();
            // It binds only what the Thing has, but the stage's home.
            for property in named(&panel, AffordanceKind::Property) {
                assert!(
                    crate::thing::PROPERTIES.contains(&property.as_str()),
                    "{property}"
                );
            }
            for action in named(&panel, AffordanceKind::Action) {
                assert!(crate::thing::ACTIONS.contains(&action.as_str()), "{action}");
            }
            let others: Vec<Affordance> = (panel.affordances().into_iter())
                .filter(|a| a.thing.is_some())
                .collect();
            let homes = others
                .iter()
                .all(|a| a.thing.as_deref() == Some(names::STAGE) && a.name == "home");
            assert!(
                homes && others.len() == usize::from(simulated.stage),
                "{others:?}"
            );
        }
    }

    #[test]
    fn each_section_is_of_a_device_that_is_the_simulators() {
        let text = |simulated| serde_json::to_string(&panel(simulated, None)).unwrap();
        let stage_alone = text(Simulated {
            stage: true,
            camera: false,
        });
        assert!(stage_alone.contains("stage_stall"));
        assert!(!stage_alone.contains("camera_stall") && !stage_alone.contains(SAMPLE_TYPE));
        let camera_alone = text(Simulated {
            stage: false,
            camera: true,
        });
        assert!(camera_alone.contains("camera_disconnect") && camera_alone.contains(SAMPLE_TYPE));
        assert!(!camera_alone.contains("stage_stall") && !camera_alone.contains("\"home\""));
        // Every fault has its button, when both are.
        let both = text(BOTH);
        for fault in Fault::ALL {
            assert!(both.contains(&format!("\"{}\"", fault.name())), "{fault:?}");
        }
    }

    #[test]
    fn the_picture_on_the_slide_is_named() {
        let picture = PictureInfo {
            name: Some("green.png".into()),
            width: 64,
            height: 48,
            uploaded: true,
        };
        let text = serde_json::to_string(&panel(BOTH, Some(&picture))).unwrap();
        assert!(text.contains("green.png: 64 × 48 pixels."), "{text}");
        let none = serde_json::to_string(&panel(BOTH, None)).unwrap();
        assert!(none.contains("No picture has been uploaded yet."));
    }
}
