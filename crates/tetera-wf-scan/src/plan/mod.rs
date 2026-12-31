//! Where a scan goes (P4.01, ADR-0048, docs/phases/m4.md): the sites of a snake, a raster and
//! a list of places, and the histo scan's spiral, which grows around the sample as it finds
//! it. A planner is pure, with no device and no clock: it gives the next site, is told what
//! each gave, and ends saying why.
//!
//! Declared empty by M4's kickoff, for P4.01 to fill in.
