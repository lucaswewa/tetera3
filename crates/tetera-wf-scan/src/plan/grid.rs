//! A snake or a raster over a grid of columns and rows, from where the stage is as its first
//! corner (microscope's `RegularGrid`).

use super::{
    End, GridSettings, MOST_SITES, Next, Outcome, Planner, Site, Step, Travel, View, Visit, said_at,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tetera_ext_api::core::{Error, PointUm, Result};

/// The order a grid's sites are visited in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Order {
    /// Every other row run back, so that every move is to a neighbouring field.
    Snake,
    /// Every row the same way, from its first column to its last.
    Raster,
}

/// A snake or a raster over a grid of columns and rows. The start is its first corner, and
/// the grid runs right and down in the image from it: column i of row j is i steps across and
/// j steps down from the start. Every site is known, and within the stage's travel, before
/// the first is visited.
#[derive(Debug, Clone)]
pub struct Grid {
    order: Order,
    step: Step,
    sites: Vec<Site>,
    visits: Vec<Visit>,
    next: Option<Next>,
}

impl Grid {
    /// The grid `settings` say, in `order`, from `start`, its fields `view`'s, within
    /// `travel`: refused, saying why, where the settings have a problem, the step can't be
    /// made, or a site is beyond the travel.
    pub fn new(
        order: Order,
        settings: &GridSettings,
        view: &View,
        start: PointUm,
        travel: &Travel,
    ) -> Result<Grid> {
        settings.check()?;
        let step = Step::new(view, settings.overlap)?;
        Self::from_step(order, step, settings.columns, settings.rows, start, travel)
    }

    /// `columns` by `rows` sites, `step` apart, in `order`, from `start`, within `travel`:
    /// refused, saying why, for a step that [`Step::from_vectors`] refuses, a count of zero,
    /// more than [`MOST_SITES`], or a site beyond the travel.
    pub fn from_step(
        order: Order,
        step: Step,
        columns: u32,
        rows: u32,
        start: PointUm,
        travel: &Travel,
    ) -> Result<Grid> {
        let step = Step::from_vectors(step.across, step.down)?;
        if columns == 0 || rows == 0 {
            return Err(Error::invalid_argument(format!(
                "a grid of {columns} by {rows}: it has a column and a row at least"
            )));
        }
        let count = u64::from(columns) * u64::from(rows);
        if count > u64::from(MOST_SITES) {
            return Err(Error::invalid_argument(format!(
                "a grid of {columns} by {rows} is {count} sites; a scan takes at most {MOST_SITES}"
            )));
        }
        let mut sites = Vec::with_capacity(count as usize);
        for row in 0..rows {
            let back = order == Order::Snake && row % 2 == 1;
            for k in 0..columns {
                let column = if back { columns - 1 - k } else { k };
                let at = start + step.of(f64::from(column), f64::from(row));
                sites.push(Site {
                    column: Some(column),
                    row: Some(row),
                    ..Site::new(sites.len() as u32, at)
                });
            }
        }
        let beyond: Vec<(&Site, String)> = (sites.iter())
            .filter_map(|site| travel.beyond(site.at).map(|why| (site, why)))
            .collect();
        if let Some((site, why)) = beyond.first() {
            let (column, row) = (site.column.unwrap_or(0), site.row.unwrap_or(0));
            return Err(Error::invalid_argument(format!(
                "{} of the grid's {count} sites are beyond the stage's travel, the first the site \
                 in column {column} and row {row}, counted from 0, at {}: {why}",
                beyond.len(),
                said_at(site.at)
            )));
        }
        let mut grid = Grid {
            order,
            step,
            sites,
            visits: Vec::new(),
            next: None,
        };
        grid.plan_next();
        Ok(grid)
    }

    /// Its order.
    pub fn order(&self) -> Order {
        self.order
    }

    /// Its step.
    pub fn step(&self) -> Step {
        self.step
    }

    /// The next site, and its z: the z of the focused site fewest moves from it, a move being
    /// a step across or a step down, so that the two counts add; of several as near, the one
    /// visited last.
    fn plan_next(&mut self) {
        self.next = self.sites.get(self.visits.len()).map(|site| {
            let moves = |visit: &Visit| {
                let along = |a: Option<u32>, b: Option<u32>| {
                    u64::from(a.unwrap_or(0).abs_diff(b.unwrap_or(0)))
                };
                along(site.column, visit.site.column) + along(site.row, visit.site.row)
            };
            let nearest = (self.visits.iter().rev())
                .filter(|visit| visit.focused)
                .min_by_key(|visit| moves(visit));
            Next {
                site: site.clone(),
                z: nearest.map(|visit| visit.z),
            }
        });
    }
}

impl Planner for Grid {
    fn next(&self) -> Option<Next> {
        self.next.clone()
    }

    fn visited(&mut self, outcome: Outcome) {
        let Some(site) = self.sites.get(self.visits.len()) else {
            return;
        };
        self.visits.push(Visit::of(site.clone(), outcome));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::Bounds;
    use tetera_ext_api::core::{Um, VectorUm};

    /// The z the next site begins from: none until a focus is found.
    fn z_of(grid: &Grid) -> Option<Um> {
        grid.next().and_then(|next| next.z)
    }

    fn travel() -> Travel {
        let wide = Bounds::new(Um(-1e6), Um(1e6)).unwrap();
        Travel {
            x: wide,
            y: wide,
            z: wide,
        }
    }

    #[test]
    fn a_grid_gives_nothing_once_every_site_is_visited_and_takes_no_more() {
        let step = Step::from_vectors(VectorUm::new(10.0, 0.0), VectorUm::new(0.0, 10.0)).unwrap();
        let mut grid =
            Grid::from_step(Order::Raster, step, 2, 1, PointUm::ORIGIN, &travel()).unwrap();
        assert_eq!(z_of(&grid), None);
        grid.visited(Outcome::in_focus(Um(3.0)));
        assert_eq!(z_of(&grid), Some(Um(3.0)));
        grid.visited(Outcome::background(Um(4.0)));
        assert_eq!(grid.ended(), Some(End::AllVisited));
        assert!(grid.next().is_none());
        grid.visited(Outcome::in_focus(Um(5.0)));
        assert_eq!(grid.visits().len(), 2);
    }
}
