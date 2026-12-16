//! Runner v2 (docs/RUNNER-V2.md, docs/PLAN-RUNNER-V2.md): the plan lives in the database and its Markdown file is
//! only a view; each step is a contract the runner checks itself; agents report through runner tools; one grants
//! table, one timeline per run. Built beside v1 (`run.rs`), which stays the default until the switch-over.

pub mod audit;
pub mod baseline;
pub mod blockers;
pub mod case;
pub mod change;
pub mod chat;
pub mod checks;
pub mod claims;
pub mod commands;
pub mod copysite;
pub mod db;
pub mod doctor;
pub mod gate;
pub mod grants;
pub mod handover;
pub mod import;
pub mod index;
pub mod index_first;
pub mod interview;
pub mod judge;
pub mod judgeread;
pub mod kept;
pub mod lanes;
pub mod locks;
pub mod loopguard;
pub mod notes;
pub mod ownerstep;
pub mod pieces;
pub mod procgrant;
pub mod redproof;
pub mod report;
pub mod retro;
pub mod review;
pub mod run;
pub mod runjudge;
pub mod screen;
pub mod slices;
pub mod start;
pub mod startform;
pub mod static_scan;
pub mod testcount;
pub mod tools;
pub mod view;
pub mod ways;
