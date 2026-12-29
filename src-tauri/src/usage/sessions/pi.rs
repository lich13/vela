//! pi's session files as the others are read; what they tell is told by
//! `pi_sessions`.
use super::{Cursor, Round, Source};
use crate::{
    storage::Result,
    usage::{
        model::Record,
        pi_sessions::{self, Exhausted, Routes},
    },
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(super) struct Sessions {
    routes: Routes,
    /// What pi's providers said of their allowances, the latest of each.
    exhausted: BTreeMap<String, Exhausted>,
}
impl Sessions {
    pub(super) fn new(home: &Path, data_dir: Option<&Path>) -> Self {
        Self {
            routes: Routes::load(home, data_dir),
            exhausted: BTreeMap::new(),
        }
    }
}
impl Source for Sessions {
    fn files(&self, home: &Path) -> Result<Vec<PathBuf>> {
        pi_sessions::paths(home, std::env::var_os("PI_CODING_AGENT_SESSION_DIR"))
    }
    fn read(&mut self, v: &Value, c: &mut Cursor, at: i64) -> Vec<Record> {
        let records = pi_sessions::parse(v, &mut c.pi, at, &self.routes);
        for told in c.pi.exhausted.drain(..) {
            let known = self.exhausted.get(&told.provider);
            if known.is_none_or(|known| told.at > known.at) {
                self.exhausted.insert(told.provider.clone(), told);
            }
        }
        records
    }
    fn finish(&mut self, round: &mut Round) {
        for told in self.exhausted.values() {
            // Told again by the next read of the file that tells it.
            if let Err(error) = round.store.save_pi_allowance(told) {
                round.report.failed(&error);
            }
        }
    }
}
