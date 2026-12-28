//! The node in the live view (ADR-0034): `preview`'s `live_node`, any registered node that
//! takes an image and gives one, run on every preview after the resize and before the
//! display transform, so that it runs on the small image, live.
//!
//! - **The recipe:** P1.14's, for each session's shape, with the ISP's steps put in where
//!   the host has an ISP, as the server's has them (ADR-0039), and the node in it as the step
//!   [`LIVE_STEP`]: fed by `fit`'s image, the frame resized to the preview, and feeding
//!   what `fit` fed, `display`; or `jpeg`, for frames of bytes, which skip the display
//!   transform. The Thing sets it on the acquisition, in place of the server's, each time
//!   the choice changes, for every session from its next frame.
//! - **The choice,** checked as it is written: a node registered, whose latest version may
//!   run live, takes one image and gives one; its parameters as its schema and the node
//!   take them; and its types fitting the recipe's, for the camera's format now. A choice
//!   refused changes nothing.
//! - **Kept** in the settings store, for the owner `preview`, so that it is there after a
//!   restart. A start takes it up if it would be taken as it is written: one not
//!   registered then, no longer one the live view can run, or whose parameters its node no
//!   longer takes, is cleared, and the log says so.
//! - **Taken out** as it fails ([`Live::failed`]): in memory and in the store, the recipe
//!   set without it, so that the live view goes on without it, and `live_node_error` and
//!   the log saying why.
//! - **A slow node** lowers each session's rate to what its runs allow, and stalls nothing
//!   else: a session takes the newest frame each time it is free, and the frames that came
//!   meanwhile give way to it, as for any recipe (ADR-0023).

use crate::feed::{LORES_SIZE, lock};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};
use teta_wot::prelude::Prop;
use tetera_acquire::{Acquisition, PreviewRecipe, Shape};
use tetera_api_core::Host;
use tetera_core::{Error, Result, ResultExt};
use tetera_ext_api::Registrar;
use tetera_ext_api::node::{Descriptor, NodeUse, PortType, Recipe, Target};
use tetera_ext_api::ui::{OwnerId, Settings, SettingsStore};
use tetera_nodes_isp::Isp;
use tetera_nodes_stock::preview;

/// The live view's node's id among the preview recipe's steps.
pub const LIVE_STEP: &str = "live";

/// The step whose image the node takes: P1.14's resize.
const FIT: &str = "fit";

/// What the node takes, as the recipe names it: `fit`'s image.
const FIT_IMAGE: &str = "fit.image";

/// The owner the preview Thing's settings are kept for.
const OWNER: &str = "preview";

/// The setting the node is kept in.
const SETTING: &str = "live_node";

/// The JPEG quality a choice is checked at: a session's own changes no step of the recipe
/// but the JPEG's parameters.
const QUALITY: u8 = 80;

/// The node in the live view, as `live_node` has it: a registered node's id, and its
/// parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiveNode {
    /// The node's id, as it is registered, such as `tetera.crop`. Its latest version runs.
    pub node: String,
    /// Its parameters, as its schema describes them: none, if left out.
    #[serde(default)]
    pub parameters: Map<String, Value>,
}

/// A node the live view can run, as `live_nodes` lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LiveNodeInfo {
    /// The node's id.
    pub node: String,
    /// Its latest version, the one that runs.
    pub version: String,
    /// What it does, in a sentence.
    pub summary: String,
    /// Its parameters' JSON Schema.
    pub parameters: Value,
    /// The extension that registered it.
    pub by: String,
}

/// Why the live view's node was taken out, as `live_node_error` says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LiveNodeError {
    /// The node's id.
    pub node: String,
    /// Why, in words: what failed, or why the live view can't run it.
    pub error: String,
}

/// The preview Thing's settings, kept for [`OWNER`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
struct Kept {
    /// The node in the live view, if one is chosen.
    live_node: Option<LiveNode>,
}

/// A node the live view runs: its choice, and the ports of its latest version that the
/// preview's image goes in by and comes out of.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Chosen {
    node: LiveNode,
    input: String,
    output: String,
}

impl Chosen {
    /// `node`, if `descriptor`, its latest version's, is one the live view can run:
    /// [`InvalidArgument`] saying why not.
    ///
    /// [`InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
    fn of(node: LiveNode, descriptor: &Descriptor) -> Result<Chosen> {
        let (input, output) = ports(descriptor)?;
        Ok(Chosen {
            node,
            input,
            output,
        })
    }
}

/// The ports the preview's image goes in by and comes out of, if the live view can run a
/// node of `descriptor`: one that may run live, takes one input, an image, and gives one
/// image, beside anything else it gives. [`InvalidArgument`] saying why not.
///
/// [`InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
fn ports(descriptor: &Descriptor) -> Result<(String, String)> {
    let refused = |why: &str| Error::invalid_argument(format!("node `{}` {why}", descriptor.id));
    if !descriptor.live {
        return Err(refused(
            "may not run live, and the live view runs it on every preview",
        ));
    }
    let input = match descriptor.inputs.as_slice() {
        [one] if is_image(&one.ty) => one.name.to_string(),
        _ => return Err(refused("doesn't take one input, an image, the preview's")),
    };
    let images: Vec<&str> = (descriptor.outputs.iter())
        .filter(|port| is_image(&port.ty))
        .map(|port| port.name.as_ref())
        .collect();
    match images[..] {
        [one] => Ok((input, one.to_owned())),
        _ => Err(refused(
            "doesn't give one image, the one the live view would show",
        )),
    }
}

/// Whether a port of type `ty` carries an image, of any channels and samples.
fn is_image(ty: &PortType) -> bool {
    matches!(ty, PortType::Image { .. })
}

/// `recipe`, P1.14's preview recipe, with `chosen` in it as [`LIVE_STEP`], right after
/// `fit`: fed by `fit`'s image, and feeding whatever `fit`'s image fed. [`Internal`] if it
/// has no `fit`.
///
/// [`Internal`]: tetera_core::ErrorKind::Internal
pub(crate) fn with_node(mut recipe: Recipe, chosen: &Chosen) -> Result<Recipe> {
    let at = (recipe.nodes.iter().position(|n| n.id == FIT)).ok_or_else(|| {
        let name = &recipe.name;
        Error::internal(format!("the preview's recipe `{name}` has no step `{FIT}`"))
    })?;
    let shown = format!("{LIVE_STEP}.{}", chosen.output);
    let readers = (recipe.nodes.iter_mut()).flat_map(|n| n.inputs.values_mut());
    for source in readers.chain(recipe.outputs.values_mut()) {
        if source == FIT_IMAGE {
            source.clone_from(&shown);
        }
    }
    let node = NodeUse {
        id: LIVE_STEP.to_owned(),
        node: chosen.node.node.clone(),
        version: None,
        parameters: chosen.node.parameters.clone(),
        inputs: BTreeMap::from([(chosen.input.clone(), FIT_IMAGE.to_owned())]),
    };
    recipe.nodes.insert(at + 1, node);
    Ok(recipe)
}

/// P1.14's preview recipe for `shape`, with `isp`'s steps put in, if there is an ISP: the
/// recipe the server sets on the acquisition, which the node goes into.
fn stock(isp: Option<&Isp>, shape: &Shape) -> Result<Recipe> {
    let recipe = preview::recipe(shape.format, shape.size, shape.bin, shape.quality)?;
    match isp {
        Some(isp) => isp.preview(recipe, shape),
        None => Ok(recipe),
    }
}

/// The preview's recipe, as the Thing sets it on the acquisition: P1.14's for each shape,
/// with the ISP's steps and the node chosen in it, if one is. Each choice is a maker of its
/// own, of its generation, so that a failure is told of the choice it was the failure of.
struct Maker {
    /// The ISP, where the host has one.
    isp: Option<Arc<Isp>>,
    chosen: Option<Chosen>,
    /// The choice's generation, as [`Live`] counts them.
    generation: u64,
    /// What is told when the recipe fails with the node in it.
    live: Weak<Live>,
}

impl PreviewRecipe for Maker {
    fn recipe(&self, shape: &Shape) -> Result<Recipe> {
        let recipe = stock(self.isp.as_deref(), shape)?;
        match &self.chosen {
            Some(chosen) => with_node(recipe, chosen),
            None => Ok(recipe),
        }
    }

    /// A frame failed with the node in the recipe: the node is taken out. P1.14's recipe
    /// alone plans and runs for every format the preview shows, and the ISP's steps give a
    /// frame back as it came where nothing fits it, so a failure with the node in it is the
    /// node's doing (ADR-0034, ADR-0039).
    fn failed(&self, error: &Error) {
        if self.chosen.is_some()
            && let Some(live) = self.live.upgrade()
        {
            live.failed(self.generation, error);
        }
    }
}

/// The live view's node: the choice, kept, checked and set on the acquisition, and why the
/// last was taken out.
pub(crate) struct Live {
    acquisition: Arc<Acquisition>,
    /// The ISP among the host's services, whose steps the recipe has, as the server's does.
    isp: Option<Arc<Isp>>,
    registrar: Arc<Registrar>,
    /// Whether the compute backend has a GPU, for the nodes that run on one alone.
    gpu: bool,
    store: Arc<dyn SettingsStore>,
    owner: OwnerId,
    settings: Settings,
    /// The choice, and its generation: one more each time it changes. Held while it
    /// changes, so that the store and the acquisition are told in order.
    chosen: Mutex<(u64, Option<Chosen>)>,
    /// Why the node was last taken out, if one has been since the server started; none
    /// again once one is chosen.
    pub(crate) error: Prop<Option<LiveNodeError>>,
}

impl Live {
    /// The live view's node for `acquisition`, among `host`'s services: the one kept, set
    /// on the acquisition now, if it would be taken as it is written; if not, none, the one
    /// kept cleared, and the log and `live_node_error` saying why.
    pub(crate) fn new(host: &Host, acquisition: Arc<Acquisition>) -> Arc<Live> {
        let settings = Settings::typed::<Kept>(1).expect("its settings are an object");
        let owner = OwnerId::new(OWNER).expect("its owner's id is one");
        let live = Arc::new(Live {
            acquisition,
            isp: host.services().get::<Isp>(),
            registrar: host.registrar().clone(),
            gpu: host.backend().name == "cuda",
            store: host.settings().clone(),
            owner,
            settings,
            chosen: Mutex::new((0, None)),
            error: Prop::new(None),
        });
        live.resume();
        live
    }

    /// Takes up the choice kept, if it would be taken as it is written.
    fn resume(self: &Arc<Self>) {
        let kept = self.settings.read_as::<Kept>(&*self.store, &self.owner);
        let kept = kept.unwrap_or_else(|e| {
            tracing::warn!("the preview's settings don't read, and are taken as unset: {e}");
            Kept::default()
        });
        let mut chosen = lock(&self.chosen);
        if let Some(node) = kept.live_node {
            let id = node.node.clone();
            let found = (self.eligible(node)).and_then(|f| self.check(&f).map(|()| f));
            match found {
                Ok(found) => {
                    tracing::info!("the live view runs the node `{id}`, as it was kept");
                    chosen.1 = Some(found);
                }
                Err(e) => {
                    tracing::warn!("the live view's node `{id}` is taken out: {e}");
                    self.forget(&id);
                    let error = e.to_string();
                    let _ = self.error.set(Some(LiveNodeError { node: id, error }));
                }
            }
        }
        self.apply(&mut chosen);
    }

    /// The node in the live view, if one is.
    pub(crate) fn get(&self) -> Option<LiveNode> {
        lock(&self.chosen).1.as_ref().map(|c| c.node.clone())
    }

    /// Chooses `node` for the live view, or none: checked, kept, and set on the
    /// acquisition, for every session from its next frame, and `live_node_error` cleared.
    /// A node refused changes nothing: [`NotFound`] if it isn't registered, and
    /// [`InvalidArgument`] if the live view can't run it or the recipe with it won't plan,
    /// saying why.
    ///
    /// [`NotFound`]: tetera_core::ErrorKind::NotFound
    /// [`InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
    pub(crate) fn set(self: &Arc<Self>, node: Option<LiveNode>) -> Result<()> {
        let found = node.map(|n| self.eligible(n)).transpose()?;
        if let Some(found) = &found {
            self.check(found)?;
        }
        let mut chosen = lock(&self.chosen);
        self.keep(found.as_ref().map(|c| &c.node))?;
        match &found {
            Some(found) => tracing::info!("the live view runs the node `{}`", found.node.node),
            None => tracing::info!("the live view runs no node"),
        }
        chosen.1 = found;
        self.apply(&mut chosen);
        let _ = self.error.set(None);
        Ok(())
    }

    /// Takes the node of the choice `generation` out of the live view, as a frame failed
    /// with it for `error`: in memory and in the store, the recipe set without it, and
    /// `live_node_error` and the log saying why. Nothing, if the choice has changed since.
    /// A run its session's stop cancels is never told (`PreviewRecipe::failed`).
    pub(crate) fn failed(self: &Arc<Self>, generation: u64, error: &Error) {
        let mut chosen = lock(&self.chosen);
        if chosen.0 != generation {
            return;
        }
        let Some(out) = chosen.1.take() else {
            return;
        };
        let id = out.node.node;
        tracing::warn!("the live view's node `{id}` failed, and is taken out: {error}");
        self.forget(&id);
        self.apply(&mut chosen);
        let error = error.to_string();
        let _ = self.error.set(Some(LiveNodeError { node: id, error }));
    }

    /// The nodes the live view can run: of each node registered, its latest version, if
    /// the live view can run it; by id.
    pub(crate) fn nodes(&self) -> Vec<LiveNodeInfo> {
        let mut latest = BTreeMap::new();
        for (id, version, registered) in self.registrar.nodes().iter() {
            // Each id's versions come oldest first.
            latest.insert(id, (version, registered));
        }
        let runnable = latest.into_values().filter_map(|(version, registered)| {
            let descriptor = registered.item.descriptor();
            ports(descriptor).ok()?;
            Some(LiveNodeInfo {
                node: descriptor.id.to_string(),
                version: version.to_string(),
                summary: descriptor.summary.to_string(),
                parameters: descriptor.parameters.clone(),
                by: registered.by.clone(),
            })
        });
        runnable.collect()
    }

    /// `node`, if it is registered and the live view can run its latest version.
    fn eligible(&self, node: LiveNode) -> Result<Chosen> {
        let found = self.registrar.nodes().find(&node.node, None)?;
        let descriptor = found.descriptor().clone();
        Chosen::of(node, &descriptor)
    }

    /// Whether the preview's recipe plans with `chosen` in it, for the camera's frames as
    /// it gives them now, at the low-resolution stream's size: every problem it has if not,
    /// as [`InvalidArgument`]. Its nodes are prepared, as a plan prepares them.
    ///
    /// [`InvalidArgument`]: tetera_core::ErrorKind::InvalidArgument
    fn check(&self, chosen: &Chosen) -> Result<()> {
        let camera = (self.acquisition.camera())
            .ok_or_else(|| Error::not_found("the instrument has no camera"))?;
        let shape = Shape {
            format: camera.config().format,
            region: LORES_SIZE,
            bin: 1,
            size: LORES_SIZE,
            quality: QUALITY,
        };
        let recipe =
            stock(self.isp.as_deref(), &shape).context("the live view of the camera's frames")?;
        let recipe = with_node(recipe, chosen)?;
        let target = match self.gpu {
            true => Target::live().with_gpu(),
            false => Target::live(),
        };
        tetera_ext_api::node::check(&recipe, self.registrar.nodes(), target)?;
        Ok(())
    }

    /// Keeps `node` as the live view's, for the next start.
    fn keep(&self, node: Option<&LiveNode>) -> Result<()> {
        let value = serde_json::to_value(node)
            .map_err(|e| Error::internal(format!("the live view's node as JSON: {e}")))?;
        let kept = self.settings.set(&*self.store, &self.owner, SETTING, value);
        kept.map(drop)
    }

    /// Keeps no node, the node `id` taken out: the log says so if it can't.
    fn forget(&self, id: &str) {
        if let Err(e) = self.keep(None) {
            tracing::warn!("the live view's node `{id}` is still kept: {e}");
        }
    }

    /// Sets the recipe of the choice in `chosen` on the acquisition, as its next
    /// generation.
    fn apply(self: &Arc<Self>, chosen: &mut (u64, Option<Chosen>)) {
        chosen.0 += 1;
        self.acquisition.set_preview_recipe(Maker {
            isp: self.isp.clone(),
            chosen: chosen.1.clone(),
            generation: chosen.0,
            live: Arc::downgrade(self),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tetera_core::ErrorKind;
    use tetera_ext_api::core::frame::{BayerPattern, PixelFormat};
    use tetera_ext_api::node::{Channels, PortSpec, SampleType, Version};

    /// A node of `inputs` and `outputs`, by name and type, live or not.
    fn descriptor(inputs: &[(&str, PortType)], outputs: &[(&str, PortType)]) -> Descriptor {
        let ports = |side: &[(&str, PortType)]| -> Vec<PortSpec> {
            (side.iter())
                .map(|(name, ty)| PortSpec::new(name.to_string(), *ty, "A port."))
                .collect()
        };
        let mut d = Descriptor::new("test.node", Version::new(1, 0, 0), "A test's node.");
        d.inputs = ports(inputs);
        d.outputs = ports(outputs);
        d.live()
    }

    fn chosen(input: &str, output: &str) -> Chosen {
        Chosen {
            node: LiveNode {
                node: "test.node".into(),
                parameters: Map::from_iter([("value".to_owned(), json!(7))]),
            },
            input: input.into(),
            output: output.into(),
        }
    }

    const SIM: PixelFormat = PixelFormat::Bayer16 {
        pattern: BayerPattern::Rggb,
        significant_bits: 12,
    };

    #[test]
    fn the_node_goes_after_the_resize_and_before_the_display_transform() {
        let stock = preview::recipe(SIM, (640, 480), 1, 80).unwrap();
        let recipe = with_node(stock.clone(), &chosen("pixels", "out")).unwrap();
        let ids: Vec<&str> = recipe.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["bin", "rgb", "fit", "live", "display", "jpeg"]);
        let live = &recipe.nodes[3];
        assert_eq!(live.node, "test.node");
        assert_eq!(live.version, None, "its latest");
        assert_eq!(live.parameters["value"], json!(7));
        assert_eq!(
            live.inputs,
            BTreeMap::from([("pixels".into(), "fit.image".into())])
        );
        assert_eq!(recipe.nodes[4].inputs["image"], "live.out");
        // Nothing else changes.
        assert_eq!(recipe.outputs, stock.outputs);
        let others = |r: &Recipe| -> Vec<NodeUse> {
            (r.nodes.iter())
                .filter(|n| n.id != "live" && n.id != "display")
                .cloned()
                .collect()
        };
        assert_eq!(others(&recipe), others(&stock));
    }

    #[test]
    fn frames_of_bytes_have_the_node_feed_the_jpeg() {
        for format in [PixelFormat::Mono8, PixelFormat::Rgb8] {
            let stock = preview::recipe(format, (320, 240), 1, 60).unwrap();
            let recipe = with_node(stock, &chosen("image", "image")).unwrap();
            let ids: Vec<&str> = recipe.nodes.iter().map(|n| n.id.as_str()).collect();
            assert_eq!(ids, ["fit", "live", "jpeg"], "{format:?}");
            assert_eq!(recipe.nodes[1].inputs["image"], "fit.image");
            assert_eq!(recipe.nodes[2].inputs["image"], "live.image");
        }
        let words = preview::recipe(
            PixelFormat::Mono16 {
                significant_bits: 10,
            },
            (8, 8),
            1,
            9,
        );
        let recipe = with_node(words.unwrap(), &chosen("image", "image")).unwrap();
        let ids: Vec<&str> = recipe.nodes.iter().map(|n| n.id.as_str()).collect();
        assert_eq!(ids, ["fit", "live", "display", "jpeg"]);
    }

    #[test]
    fn a_recipe_without_the_resize_is_refused() {
        let mut stock = preview::recipe(PixelFormat::Mono8, (8, 8), 1, 9).unwrap();
        stock.nodes.retain(|n| n.id != "fit");
        let refused = with_node(stock, &chosen("image", "image")).unwrap_err();
        assert_eq!(refused.kind(), ErrorKind::Internal);
        assert!(
            refused.to_string().contains("has no step `fit`"),
            "{refused}"
        );
    }

    #[test]
    fn the_live_view_runs_a_live_node_of_one_image_in_and_one_out() {
        let any = PortType::ANY_IMAGE;
        let grey = PortType::image(Channels::One, SampleType::U8);
        let ports_of = |i: &[(&str, PortType)], o: &[(&str, PortType)]| ports(&descriptor(i, o));
        assert_eq!(
            ports_of(&[("pixels", any)], &[("out", any)]).unwrap(),
            ("pixels".to_owned(), "out".to_owned())
        );
        // Beside its image, it may give anything else, which the live view lets go.
        let measured = ports_of(
            &[("image", grey)],
            &[("stats", PortType::Table), ("image", any)],
        );
        assert_eq!(measured.unwrap(), ("image".to_owned(), "image".to_owned()));
        let refused = [
            (ports_of(&[], &[("image", any)]), "doesn't take one input"),
            (
                ports_of(&[("raw", PortType::Raw)], &[("image", any)]),
                "doesn't take one input",
            ),
            (
                ports_of(&[("a", any), ("b", any)], &[("image", any)]),
                "doesn't take one input",
            ),
            (ports_of(&[("image", any)], &[]), "doesn't give one image"),
            (
                ports_of(&[("image", any)], &[("mask", PortType::Mask)]),
                "doesn't give one image",
            ),
            (
                ports_of(&[("image", any)], &[("a", any), ("b", any)]),
                "doesn't give one image",
            ),
        ];
        for (ports, why) in refused {
            let e = ports.unwrap_err();
            assert_eq!(e.kind(), ErrorKind::InvalidArgument);
            assert!(e.to_string().starts_with("node `test.node` "), "{e}");
            assert!(e.to_string().contains(why), "{e}");
        }
        let mut batch = descriptor(&[("image", any)], &[("image", any)]);
        batch.live = false;
        let e = ports(&batch).unwrap_err();
        assert!(e.to_string().contains("may not run live"), "{e}");
    }

    #[test]
    fn its_settings_and_its_value_read_as_they_are_written() {
        Settings::typed::<Kept>(1)
            .unwrap()
            .check_migrations()
            .unwrap();
        OwnerId::new(OWNER).unwrap();
        let node: LiveNode = serde_json::from_value(json!({"node": "tetera.crop"})).unwrap();
        assert!(node.parameters.is_empty(), "none, left out");
        let written = json!({"node": "tetera.crop", "parameters": {"x": 1}});
        let node: LiveNode = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(serde_json::to_value(&node).unwrap(), written);
        let unknown = json!({"node": "tetera.crop", "version": "^1"});
        assert!(serde_json::from_value::<LiveNode>(unknown).is_err());
        let kept: Kept = serde_json::from_value(json!({})).unwrap();
        assert_eq!(kept, Kept::default());
    }
}
