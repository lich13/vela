//! How the accounts saved of an app are changed.
use crate::{
    errors::code,
    storage::{AppError, Result},
};

/// The accounts saved of an app. Whose a login is, how it is read and
/// written and which locks that takes stay with the app.
pub(crate) trait Vault: Sized {
    /// The app, as its accounts are spoken of.
    const APP: &'static str;
    /// Said of an account that is not saved.
    const UNKNOWN: &'static str;
    /// Said of an account that is not deleted for being the one in use.
    const IN_USE: &'static str;
    /// Said where the accounts are no longer as they were last looked at.
    const CHANGED: &'static str;
    type Paths;
    /// What a window is told of the accounts.
    type State;
    fn load(paths: &Self::Paths) -> Result<Self>;
    fn save(&self, paths: &Self::Paths) -> Result<()>;
    fn ids(&self) -> impl Iterator<Item = &str>;
    fn revision(state: &Self::State) -> &str;
    fn is_current(state: &Self::State, id: &str) -> bool;

    /// Refuses what was asked for against another state than `state`.
    fn verify(state: Self::State, expected: &str) -> Result<Self::State> {
        if Self::revision(&state) != expected {
            return Err(AppError::new(code::CONFLICT, Self::CHANGED));
        }
        Ok(state)
    }
    fn index_of(&self, id: &str) -> Result<usize> {
        self.ids()
            .position(|saved| saved == id)
            .ok_or_else(|| AppError::new(code::ACCOUNT, Self::UNKNOWN))
    }
    /// Where the account `id` is that is to be deleted. The one in use may
    /// not be: its login would be saved again the moment it is looked at.
    fn deletable(&self, id: &str, state: &Self::State) -> Result<usize> {
        let index = self.index_of(id)?;
        if Self::is_current(state, id) {
            return Err(AppError::new(code::CONFLICT, Self::IN_USE));
        }
        Ok(index)
    }
    /// Refuses an export of no account or of one that is not saved.
    fn exportable(&self, ids: &[String]) -> Result<()> {
        let refused = |message: String| Err(AppError::new(code::ACCOUNT, &message));
        if ids.is_empty() {
            return refused(format!("请选择要导出的 {} 账号", Self::APP));
        }
        if ids.iter().any(|id| !self.ids().any(|saved| saved == id)) {
            return refused(format!("所选 {} 账号已不存在", Self::APP));
        }
        Ok(())
    }
}
/// Has `alter` change the saved accounts, given them and the state `look`
/// gives of them, if that state is still the one `expected` names; `alter`
/// answers whether it changed anything. Answers the state after. The caller
/// holds the lock around the vault, and `look` takes the login that is in
/// use into it.
pub(crate) fn change<V: Vault>(
    paths: &V::Paths,
    expected: &str,
    look: impl Fn() -> Result<V::State>,
    alter: impl FnOnce(&mut V, &V::State) -> Result<bool>,
) -> Result<V::State> {
    let before = V::verify(look()?, expected)?;
    let mut vault = V::load(paths)?;
    if !alter(&mut vault, &before)? {
        return Ok(before);
    }
    vault.save(paths)?;
    look()
}
/// Whether a login of an imported file that ends at `theirs` takes the place
/// of the saved one, which ends at `ours`: a renewed login ends later, which
/// is all that tells two logins of one account apart.
pub(crate) fn outlasts(theirs: Option<i64>, ours: Option<i64>) -> bool {
    match (theirs, ours) {
        (Some(theirs), Some(ours)) => theirs > ours,
        (theirs, _) => theirs.is_some(),
    }
}
