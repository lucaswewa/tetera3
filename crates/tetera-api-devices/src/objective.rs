//! The `objective` Thing (ADR-0021), over the host's [`ObjectiveTurret`], whatever turret it
//! is: Tetera's objective Thing, on the HAL's turret, which microscope lacked.
//!
//! - **`positions`** are the turret's objectives, in order; **`current`** is the one in
//!   place, none while it turns or before the user has said; **`turning_to`** is the one it
//!   turns to.
//! - **`select`** turns to an objective, or, for a turret turned by hand, records that the
//!   user has put it in place. It takes the instrument lock, since a capture sees through
//!   it, and waits until the turret is still. Cancelled, it stops waiting: a turret isn't
//!   halted.

use crate::device::{self, Affordances, Provider, locked};
use crate::extra::{self, Claimed, Extended, Made, Source};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::future::Future;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;
use teta_wot::prelude::{
    Action, ActionCtx, ActionError, DataProperty, FromConfig, Prop, PropertyError, Server, Thing,
    ThingCtx, ThingDefinition,
};
use tetera_api_core::forward::Forwarder;
use tetera_api_core::{Host, error, lock, names};
use tetera_core::Result;
use tetera_ext_api::job::{InstrumentLock, LockUse};
use tetera_ext_api::ui::Panel;
use tetera_ext_api::workflow::Role;
use tetera_hal::{Objective, ObjectiveTurret, TurretCapabilities, TurretEvent, TurretReading};

/// How long a turn is waited for, by the host's clock, before `select` fails as timed out.
const TURN_WAIT: Duration = Duration::from_secs(60);

/// Its properties, as its definition gives them.
const PROPERTIES: &[&str] = &[
    "positions",
    "current",
    "turning_to",
    "capabilities",
    names::SETTINGS_UI,
];

/// Its actions, as its definition gives them.
const ACTIONS: &[&str] = &["select"];

/// Which objective `select` puts in place.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Select {
    /// Its name, as `positions` gives it, such as `10x`.
    pub(crate) name: String,
}

/// The objective turret, served as a Thing.
pub(crate) struct ObjectiveThing {
    turret: Arc<dyn ObjectiveTurret>,
    /// What it can do, as it said when the Thing was made.
    caps: TurretCapabilities,
    lock: Arc<dyn InstrumentLock>,
    provider: Option<Provider>,
    affordances: Affordances,
    current: Prop<Option<Objective>>,
    turning_to: Prop<Option<String>>,
    /// Held while what the turret said is put.
    seeing: Mutex<()>,
    forwarder: Forwarder,
}

impl ObjectiveThing {
    /// The Thing of `host`'s turret, `turret`, with its provider's settings, as the
    /// properties its definition is to have.
    pub(crate) fn new(host: &Host, turret: Arc<dyn ObjectiveTurret>) -> Made<Self> {
        let provider = Provider::of(host, Role::Objective);
        let mut taken = extra::taken(&[PROPERTIES, ACTIONS]);
        let extras = extra::settings(names::OBJECTIVE, provider.as_ref(), &mut taken);
        let thing = Self {
            caps: turret.capabilities(),
            turret,
            lock: host.jobs().lock(),
            provider,
            affordances: Affordances::new(names::OBJECTIVE, PROPERTIES, ACTIONS).with(&extras),
            current: Prop::new(None),
            turning_to: Prop::new(None),
            seeing: Mutex::new(()),
            forwarder: Forwarder::new(),
        };
        Made::new(thing, extras)
    }

    /// The provider's panel: an empty one, for a turret no provider made.
    fn panel(&self) -> Panel {
        (self.provider.as_ref()).map_or_else(Panel::default, |p| p.panel.clone())
    }

    /// Puts what the turret says, `reading`.
    fn saw(&self, reading: TurretReading) {
        let _seeing = locked(&self.seeing);
        // Its properties have no constraints, so nothing is refused.
        if self.current.read(|now| *now != reading.objective) {
            let _ = self.current.set(reading.objective);
        }
        if self.turning_to.read(|now| *now != reading.turning_to) {
            let _ = self.turning_to.set(reading.turning_to);
        }
    }

    /// Reads the turret, and puts what it says.
    fn refresh(&self) {
        match self.turret.reading() {
            Ok(reading) => self.saw(reading),
            Err(e) => tracing::debug!("the turret can't be read: {e}"),
        }
    }

    /// What the turret told. A turn, or its end, is read afresh, so that one told late never
    /// puts back what `select` has put since.
    fn told(&self, event: TurretEvent) {
        match event {
            TurretEvent::Turning { .. } | TurretEvent::InPlace { .. } => self.refresh(),
            TurretEvent::Error { kind, message } => {
                tracing::warn!("the turret failed: {}: {message}", kind.name());
            }
            // An event a later 1.x adds: what the turret is now is read afresh.
            _ => self.refresh(),
        }
    }

    /// What starting needs: the panel's bindings checked, what the turret is now read, and
    /// the turret followed.
    fn begin(self: &Arc<Self>, server: &Server) {
        let panel = self.panel();
        self.affordances.started(server, &[("panel", &panel)]);
        // Told from before it is read, so that nothing between is missed.
        let events = self.turret.subscribe();
        self.refresh();
        let thing: Weak<ObjectiveThing> = Arc::downgrade(self);
        let following = self.forwarder.start("objective thing", events, move |e| {
            thing.upgrade().map(|thing| thing.told(e)).is_some()
        });
        if let Err(e) = following {
            tracing::error!("the turret's events won't be followed: {e}");
        }
    }

    async fn select(
        self: Arc<Self>,
        ctx: ActionCtx,
        select: Select,
    ) -> std::result::Result<Option<Objective>, ActionError> {
        let title = format!("Putting the {} objective in place", select.name);
        let claim = lock::claim(&ctx, "objective.select", &title, &device::owner(&ctx));
        let _held = lock::hold(self.lock.clone(), LockUse::Exclusive, claim).await?;
        let thing = self.clone();
        let selected = device::blocking(&ctx, move |cancel| -> Result<Option<Objective>> {
            thing.turret.select(&select.name)?;
            let reading = thing.turret.wait(TURN_WAIT, cancel)?;
            let objective = reading.objective.clone();
            thing.saw(reading);
            Ok(objective)
        });
        selected.await.map_err(error::action)
    }
}

impl FromConfig for ObjectiveThing {
    type Config = Claimed<Self>;

    fn from_config(config: Claimed<Self>) -> Self {
        config.thing()
    }
}

impl Extended for ObjectiveThing {
    fn read_extra(&self, source: Source, name: &str) -> std::result::Result<Value, PropertyError> {
        extra::provider(self.provider.as_ref(), source, name)?.read(name)
    }

    fn write_extra(
        &self,
        source: Source,
        name: &str,
        value: Value,
    ) -> std::result::Result<(), PropertyError> {
        extra::provider(self.provider.as_ref(), source, name)?.write(name, value)
    }
}

impl Thing for ObjectiveThing {
    fn definition() -> ThingDefinition<Self> {
        let positions = device::read_only(|t: &ObjectiveThing| t.caps.positions.clone()).doc(
            "The turret's objectives, in order.\n\nEach with its name, model, magnification, \
             numerical aperture, working distance in mm, and the size of a camera pixel \
             through it, in µm.",
        );
        let current = DataProperty::new(|t: &ObjectiveThing| &t.current)
            .read_only()
            .doc(
                "The objective in place.\n\nNull while the turret turns, or before the user has \
                 said which is in place.",
            );
        let turning_to = DataProperty::new(|t: &ObjectiveThing| &t.turning_to)
            .read_only()
            .doc("The name of the objective the turret turns to, while it turns.");
        let capabilities = device::read_only(|t: &ObjectiveThing| t.caps.clone()).doc(
            "What the turret can do.\n\nIts model, its objectives, and whether it turns itself: \
             if not, the user turns it, and says which is in place.",
        );
        let settings_ui = device::settings_ui(|t: &ObjectiveThing| &t.affordances, |t| t.panel());
        let select = Action::new(|t: Arc<ObjectiveThing>, ctx, select: Select| {
            t.select(ctx, select)
        })
        .doc(
            "Puts the objective named `name` in place.\n\nIt turns the turret to it, or, for one \
             turned by hand, records that the user has. It takes the instrument lock, and ends \
             once the turret is still, with the objective in place.",
        );
        let definition = ThingDefinition::new("Objective")
            .description(
                "The objective turret, whatever turret fills the role: its objectives, and \
                 which is in place.",
            )
            .property("positions", positions)
            .property("current", current)
            .property("turning_to", turning_to)
            .property("capabilities", capabilities)
            .property(names::SETTINGS_UI, settings_ui)
            .action("select", select);
        extra::extended(definition)
    }

    fn start(self: Arc<Self>, ctx: ThingCtx) -> impl Future<Output = anyhow::Result<()>> + Send {
        let server = ctx.server().clone();
        async move {
            tokio::task::spawn_blocking(move || self.begin(&server)).await?;
            Ok(())
        }
    }

    async fn stop(self: Arc<Self>, _ctx: ThingCtx) {
        self.forwarder.stop().await;
    }
}
