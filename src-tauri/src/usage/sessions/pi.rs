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
    cell::LazyCell,
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub(super) struct Sessions {
    /// Read with the first line there is, and so once the files are listed:
    /// a request of a node first written meanwhile is known to be one of the
    /// gateway's.
    routes: LazyCell<Routes, Box<dyn FnOnce() -> Routes>>,
    /// What pi's providers said of their allowances, the latest of each.
    exhausted: BTreeMap<String, Exhausted>,
}
impl Sessions {
    pub(super) fn new(home: &Path, data_dir: Option<&Path>) -> Self {
        let (home, data_dir) = (home.to_owned(), data_dir.map(Path::to_owned));
        Self {
            routes: LazyCell::new(Box::new(move || Routes::load(&home, data_dir.as_deref()))),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_node_written_while_the_files_are_listed_is_known_to_be_the_gateways() {
        let home = tempfile::tempdir().unwrap();
        let models = |base: &str| {
            let node = json!({"providers": {"relay": {"baseUrl": base, "models": []}}});
            std::fs::write(home.path().join("models.json"), node.to_string()).unwrap();
        };
        models("https://relay.example.invalid/v1");
        let mut source = Sessions::new(home.path(), None);
        source.files(home.path()).unwrap();
        models(&format!(
            "http://127.0.0.1:{}/v1",
            crate::gateway::DEFAULT_SHARED_PORT
        ));
        let mut cursor = Cursor::default();
        let records: Vec<_> = include_str!("../fixtures/pi/direct.jsonl")
            .lines()
            .flat_map(|line| {
                let line = serde_json::from_str(line).unwrap();
                source.read(&line, &mut cursor, 0)
            })
            .collect();
        assert_eq!(records.len(), 1);
        let transport = &records[0].attempts[0].transport;
        assert_eq!(transport, pi_sessions::THROUGH_VELA);
    }
}
