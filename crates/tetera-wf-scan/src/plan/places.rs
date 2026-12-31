//! A list of named places, visited in its order (Tetera's `scans.positions`).

use super::{End, Next, Outcome, Planner, PositionsSettings, Site, Travel, Visit, said_at};
use tetera_ext_api::core::{Error, PointUm, Result, StagePos, Um};

/// A list of named places, visited in its order. Each begins focusing from its own z, if it
/// has one; else from the last focus found, or else from the z where the scan began. Every
/// place is within the stage's travel, its own z too, before the first is visited.
#[derive(Debug, Clone)]
pub struct Places {
    sites: Vec<Site>,
    own: Vec<Option<Um>>,
    began: Um,
    visits: Vec<Visit>,
    focus: Option<Um>,
    next: Option<Next>,
}

impl Places {
    /// The list `settings` give, for a scan begun at `start`, within `travel`: refused,
    /// saying why, where the settings have a problem, the start's z isn't a number, or a
    /// place is beyond the travel.
    pub fn new(settings: &PositionsSettings, start: StagePos, travel: &Travel) -> Result<Places> {
        settings.check()?;
        if !start.z.0.is_finite() {
            return Err(Error::invalid_argument(format!(
                "a list begun at a z of {}: a number",
                start.z.0
            )));
        }
        let mut beyond = Vec::new();
        let mut sites = Vec::with_capacity(settings.places.len());
        let mut own = Vec::with_capacity(settings.places.len());
        for place in &settings.places {
            let at = PointUm::new(place.x_um, place.y_um);
            let z = place.z_um.map(Um);
            let why = [travel.beyond(at), z.and_then(|z| travel.beyond_z(z))];
            for why in why.into_iter().flatten() {
                beyond.push(format!("place {:?}, at {}: {why}", place.name, said_at(at)));
            }
            sites.push(Site {
                name: Some(place.name.clone()),
                ..Site::new(sites.len() as u32, at)
            });
            own.push(z);
        }
        if !beyond.is_empty() {
            return Err(Error::invalid_argument(beyond.join("; ")));
        }
        let mut places = Places {
            sites,
            own,
            began: start.z,
            visits: Vec::new(),
            focus: None,
            next: None,
        };
        places.plan_next();
        Ok(places)
    }

    fn plan_next(&mut self) {
        let k = self.visits.len();
        self.next = self.sites.get(k).map(|site| Next {
            site: site.clone(),
            z: Some(self.own[k].or(self.focus).unwrap_or(self.began)),
        });
    }
}

impl Planner for Places {
    fn next(&self) -> Option<Next> {
        self.next.clone()
    }

    fn visited(&mut self, outcome: Outcome) {
        let Some(site) = self.sites.get(self.visits.len()) else {
            return;
        };
        let visit = Visit::of(site.clone(), outcome);
        if visit.focused {
            self.focus = Some(visit.z);
        }
        self.visits.push(visit);
        self.plan_next();
    }

    fn visits(&self) -> &[Visit] {
        &self.visits
    }

    fn ended(&self) -> Option<End> {
        (self.visits.len() == self.sites.len()).then_some(End::AllVisited)
    }

    fn sites(&self) -> Option<&[Site]> {
        Some(&self.sites)
    }
}
