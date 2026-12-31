//! The histo scan's spiral (microscope's `SmartSpiral`): out from where it starts, over the
//! sample as it finds it, until background surrounds what it found.

use super::{
    End, HistoSettings, MOST_SITES, Next, Outcome, Planner, Site, Step, Steps, Travel, View, Visit,
    said_at,
};
use std::collections::{HashMap, HashSet};
use tetera_ext_api::core::{Error, PointUm, Result, Um, VectorUm};

/// A place on the spiral's lattice, in half steps from its start: across the image, then down
/// it. Its main sites are at even numbers in both; its between sites at an odd one in one.
type Cell = (i64, i64);

/// The start's cell.
const START: Cell = (0, 0);

/// The histo scan's spiral. It grows out from its start, over the sample as the scan finds
/// it, and stops once background surrounds what it found, or nothing more is within its range
/// and the stage's travel. P4.01's notes say how, in their behaviour.
///
/// - **Main sites** are on the lattice of steps from the start; **between sites** are each
///   halfway between a main site imaged and one found to be background, so that the
///   sample's edge between them is imaged too.
/// - **After a main site imaged,** each of its four neighbours not yet planned or visited is
///   planned, unless it is further from the start than the range, or beyond the travel,
///   which is noted; one found to be background gets the site between. After one found to
///   be background, only the sites between it and its neighbours imaged are planned. A site
///   between plans nothing. So no site is visited twice.
/// - **The order,** after each main site: between sites first, then the fewest moves from
///   where the stage is, a move being a step across, down, or both, then from the start, then
///   the nearest in a straight line; ties as they were.
#[derive(Debug, Clone)]
pub struct Spiral {
    step: Step,
    start: PointUm,
    range_um: f64,
    travel: Travel,
    most: usize,
    /// What is left to visit, in order.
    remaining: Vec<Cell>,
    /// Every cell planned and not yet visited.
    planned: HashSet<Cell>,
    /// Every cell visited, and whether it was imaged.
    visited: HashMap<Cell, bool>,
    visits: Vec<Visit>,
    /// The cells where focus was found, with its z, in the order visited.
    focused: Vec<(Cell, Um)>,
    out_of_range: bool,
    out_of_travel: bool,
    next: Option<Next>,
    ended: Option<End>,
}

impl Spiral {
    /// The spiral `settings` say, from `start`, its fields `view`'s, within `travel`: refused,
    /// saying why, where the settings have a problem, the step can't be made, or the start is
    /// beyond the travel.
    pub fn new(
        settings: &HistoSettings,
        view: &View,
        start: PointUm,
        travel: &Travel,
    ) -> Result<Spiral> {
        settings.check()?;
        let step = Step::new(view, settings.overlap)?;
        let step = if settings.equal_steps {
            step.equal()
        } else {
            step
        };
        Self::from_step(step, settings.range_um, start, travel)
    }

    /// A spiral `step` apart from `start`, none of its sites further from it than `range_um`,
    /// in a straight line, or beyond `travel`: refused, saying why, for a step that
    /// [`Step::from_vectors`] refuses, a range that isn't a number from zero, or a start
    /// beyond the travel.
    pub fn from_step(step: Step, range_um: f64, start: PointUm, travel: &Travel) -> Result<Spiral> {
        let step = Step::from_vectors(step.across, step.down)?;
        if !(range_um.is_finite() && range_um >= 0.0) {
            return Err(Error::invalid_argument(format!(
                "a spiral's range of {range_um} µm: a number from zero"
            )));
        }
        if let Some(why) = travel.beyond(start) {
            return Err(Error::invalid_argument(format!(
                "the spiral's start, {}: {why}",
                said_at(start)
            )));
        }
        let mut spiral = Spiral {
            step,
            start,
            range_um,
            travel: *travel,
            most: MOST_SITES as usize,
            remaining: vec![START],
            planned: HashSet::from([START]),
            visited: HashMap::new(),
            visits: Vec::new(),
            focused: Vec::new(),
            out_of_range: false,
            out_of_travel: false,
            next: None,
            ended: None,
        };
        spiral.plan_next();
        Ok(spiral)
    }

    /// Its step.
    pub fn step(&self) -> Step {
        self.step
    }

    /// Its range, µm.
    pub fn range_um(&self) -> f64 {
        self.range_um
    }

    /// The stage's move from the start to `cell`.
    fn away(&self, cell: Cell) -> VectorUm {
        self.step.of(cell.0 as f64 / 2.0, cell.1 as f64 / 2.0)
    }

    /// The straight distance between `a` and `b`, in nanometres, rounded: worked from their
    /// cells, so that sites as far apart on the lattice are as far apart, however their
    /// places round.
    fn apart(&self, a: Cell, b: Cell) -> i64 {
        let d = self.away((b.0 - a.0, b.1 - a.1)).length();
        (d * 1_000.0).round() as i64
    }

    /// The four neighbours of a main site: a step back across, on across, up, and down.
    fn neighbours(cell: Cell) -> [Cell; 4] {
        let (i, j) = cell;
        [(i - 2, j), (i + 2, j), (i, j - 2), (i, j + 2)]
    }

    /// After an image at `cell`: its neighbours, or the sites between it and those found to
    /// be background.
    fn surround(&mut self, cell: Cell) {
        for n in Self::neighbours(cell) {
            if self.planned.contains(&n) {
                continue;
            }
            match self.visited.get(&n) {
                Some(true) => {}
                Some(false) => self.between(cell, n),
                None => {
                    let away = self.away(n);
                    if away.length() > self.range_um {
                        self.out_of_range = true;
                    } else if !self.travel.holds(self.start + away) {
                        self.out_of_travel = true;
                    } else {
                        self.plan(n);
                    }
                }
            }
        }
    }

    /// After background at `cell`: the sites between it and each neighbour imaged.
    fn fill(&mut self, cell: Cell) {
        for n in Self::neighbours(cell) {
            if self.visited.get(&n) == Some(&true) {
                self.between(cell, n);
            }
        }
    }

    /// Plans the site halfway between main sites `a` and `b`, an image and background. It is
    /// planned once, as the later of the two is visited: each main site is visited once.
    fn between(&mut self, a: Cell, b: Cell) {
        self.plan(((a.0 + b.0) / 2, (a.1 + b.1) / 2));
    }

    fn plan(&mut self, cell: Cell) {
        if self.planned.insert(cell) {
            self.remaining.push(cell);
        }
    }

    /// Puts what is left in order, from `here`: the fewest moves from here, then from the
    /// start, each the larger of the moves across and down, then the nearest to here. Moves
    /// are counted in half steps, so the between sites come first: each is planned half a
    /// step from where the stage is, and is visited before the next main site. The sort is
    /// stable, ties keeping their places, and works out each key once.
    fn sort(&mut self, here: Cell) {
        let moves = |a: Cell, b: Cell| (a.0 - b.0).abs().max((a.1 - b.1).abs());
        let mut remaining = std::mem::take(&mut self.remaining);
        remaining.sort_by_cached_key(|&c| (moves(here, c), moves(START, c), self.apart(here, c)));
        self.remaining = remaining;
    }

    /// The next site, and its z: the lowest focus found within a step across and a step down
    /// of it; else the lowest of those nearest to it, in a straight line.
    fn plan_next(&mut self) {
        let Some(&cell) = self.remaining.first().filter(|_| self.ended.is_none()) else {
            self.next = None;
            return;
        };
        let lowest = |zs: &mut dyn Iterator<Item = Um>| zs.min_by(|a, b| a.0.total_cmp(&b.0));
        let near = |c: &Cell| (c.0 - cell.0).abs() <= 2 && (c.1 - cell.1).abs() <= 2;
        let mut z = lowest(&mut self.focused.iter().filter(|f| near(&f.0)).map(|f| f.1));
        if z.is_none()
            && let Some(nearest) = self.focused.iter().map(|f| self.apart(cell, f.0)).min()
        {
            let pool = self
                .focused
                .iter()
                .filter(|f| self.apart(cell, f.0) == nearest);
            z = lowest(&mut pool.map(|f| f.1));
        }
        let site = Site {
            steps: Some(Steps {
                across: cell.0 as f64 / 2.0,
                down: cell.1 as f64 / 2.0,
            }),
            ..Site::new(self.visits.len() as u32, self.start + self.away(cell))
        };
        self.next = Some(Next { site, z });
    }
}

impl Planner for Spiral {
    fn next(&self) -> Option<Next> {
        self.next.clone()
    }

    fn visited(&mut self, outcome: Outcome) {
        let Some(next) = self.next.take() else {
            return;
        };
        let cell = self.remaining.remove(0);
        self.planned.remove(&cell);
        let visit = Visit::of(next.site, outcome);
        self.visited.insert(cell, visit.imaged);
        if visit.focused {
            self.focused.push((cell, visit.z));
        }
        let (imaged, between) = (visit.imaged, visit.site.between());
        self.visits.push(visit);
        if !between {
            if imaged {
                self.surround(cell);
            } else {
                self.fill(cell);
            }
            self.sort(cell);
        }
        self.ended = if self.remaining.is_empty() {
            Some(if self.out_of_range {
                End::RangeReached
            } else if self.out_of_travel {
                End::TravelReached
            } else {
                End::Surrounded
            })
        } else if self.visits.len() >= self.most {
            Some(End::MostSites)
        } else {
            None
        };
        self.plan_next();
    }

    fn visits(&self) -> &[Visit] {
        &self.visits
    }

    fn ended(&self) -> Option<End> {
        self.ended
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Bounds;

    #[test]
    fn a_spiral_ends_once_it_has_visited_the_most_sites_saying_so() {
        let wide = Bounds::new(Um(-1e9), Um(1e9)).unwrap();
        let travel = Travel {
            x: wide,
            y: wide,
            z: wide,
        };
        let step = Step::from_vectors(VectorUm::new(10.0, 0.0), VectorUm::new(0.0, 10.0)).unwrap();
        let mut spiral = Spiral::from_step(step, 1e9, PointUm::ORIGIN, &travel).unwrap();
        spiral.most = 7;
        for _ in 0..100 {
            if spiral.next().is_none() {
                break;
            }
            spiral.visited(Outcome::in_focus(Um::ZERO));
        }
        assert_eq!(spiral.visits().len(), 7);
        assert_eq!(spiral.ended(), Some(End::MostSites));
        assert!(End::MostSites.says().contains(&MOST_SITES.to_string()));
    }
}
