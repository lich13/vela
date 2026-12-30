//! The file accounts go out of Vela in and come back from.
use crate::{
    errors::code,
    storage::{AppError, Result},
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use std::marker::PhantomData;
#[cfg(any(feature = "desktop", test))]
use {crate::storage, std::path::Path};
#[cfg(feature = "desktop")]
use {crate::Runtime, serde_json::json, std::sync::Arc};

fn err(c: &str, msg: &str) -> AppError {
    AppError::new(c, msg)
}

/// Said of a file that holds an account Claude Code or pi could not be given.
pub(crate) fn unusable() -> AppError {
    err(
        code::IMPORT,
        "账号文件中有无法识别或缺少登录的账号，未导入任何账号",
    )
}
/// A file of one platform's exchanged accounts: its saved accounts as one
/// document, logins included, that Vela reads back. The desktop app keeps it
/// as a file; a server reads and writes no such file. Claude's, pi's and
/// Antigravity's differ in what they keep of an account and in the schema
/// they say they are of, which the file is named after as well.
pub(crate) struct Exchange<A> {
    /// The app, as its accounts are spoken of.
    app: &'static str,
    schema: &'static str,
    accounts: PhantomData<fn() -> A>,
}
#[derive(Serialize, Deserialize)]
struct ExchangeFile<A> {
    schema: String,
    version: u32,
    accounts: Vec<A>,
}
impl<A> Exchange<A> {
    pub(crate) const fn new(app: &'static str, schema: &'static str) -> Self {
        Self {
            app,
            schema,
            accounts: PhantomData,
        }
    }
    fn unwritable(&self) -> AppError {
        let message = format!("无法序列化 {} 账号", self.app);
        err(code::EXPORT, &message)
    }
    /// Said of a document that is no such file.
    pub(crate) fn not_exported(&self) -> AppError {
        let message = format!("所选文件不是 Vela 导出的 {} 账号文件", self.app);
        err(code::IMPORT, &message)
    }
}
impl<A: Serialize + DeserializeOwned> Exchange<A> {
    /// The document of a file of `accounts`, in the order given.
    pub(crate) fn document(&self, accounts: Vec<A>) -> Result<Value> {
        let file = ExchangeFile {
            schema: self.schema.to_owned(),
            version: 1,
            accounts,
        };
        serde_json::to_value(&file).map_err(|_| self.unwritable())
    }
    /// The accounts of `document`, which has to be such a file and not one
    /// a later version wrote.
    pub(crate) fn accounts(&self, document: Value) -> Result<Vec<A>> {
        let file: ExchangeFile<A> =
            serde_json::from_value(document).map_err(|_| self.not_exported())?;
        if file.schema != self.schema || file.version == 0 {
            return Err(self.not_exported());
        }
        if file.version > 1 {
            return Err(err(code::IMPORT, "账号文件版本较新，请更新 Vela"));
        }
        Ok(file.accounts)
    }
    /// Writes the document of an export as the file the user chose and
    /// answers how many accounts it holds. Only the desktop app writes one.
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn write(&self, document: Value, target: &Path) -> Result<usize> {
        // Written in Vela's own shape and order, whatever else was answered.
        let file: ExchangeFile<A> =
            serde_json::from_value(document).map_err(|_| self.unwritable())?;
        let bytes = serde_json::to_vec_pretty(&file).map_err(|_| self.unwritable())?;
        storage::atomic_write(target, &bytes, None)?;
        Ok(file.accounts.len())
    }
    /// The document of the file the user picked for an import. Only the
    /// desktop app reads one.
    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn read(&self, source: &Path) -> Result<Value> {
        let bytes = storage::read_optional(source)?.ok_or_else(|| self.not_exported())?;
        serde_json::from_slice(&bytes).map_err(|_| self.not_exported())
    }
}
#[cfg(feature = "desktop")]
impl<A: Serialize + DeserializeOwned + 'static> Exchange<A> {
    /// Writes the accounts `command` of `instance` gives for `args` to the
    /// file the user chooses here and answers how many it holds, or `None`
    /// where the user chose none. The document with
    /// their logins comes from that instance's Rust to this app's and
    /// reaches no window. It is asked for once; after a failure the user
    /// exports again.
    pub(crate) async fn export(
        &'static self,
        app: tauri::AppHandle,
        r: &Arc<Runtime>,
        instances: &crate::instances::Service,
        instance: &str,
        args: Value,
        command: &'static str,
    ) -> Result<Option<usize>> {
        use tauri_plugin_dialog::DialogExt;
        let failed = || err(code::EXPORT, "账号导出失败");
        let path = tauri::async_runtime::spawn_blocking(move || {
            let Some(file) = app
                .dialog()
                .file()
                .set_file_name(format!("{}.json", self.schema))
                .add_filter("JSON", &["json"])
                .blocking_save_file()
            else {
                return Ok(None);
            };
            file.into_path()
                .map(Some)
                .map_err(|_| err(code::PATH, "请选择本地路径"))
        })
        .await
        .map_err(|_| failed())??;
        let Some(path) = path else {
            return Ok(None);
        };
        let document = crate::instances::on(instances, r, instance, command, args).await?;
        tauri::async_runtime::spawn_blocking(move || self.write(document, &path).map(Some))
            .await
            .map_err(|_| failed())?
    }
    /// Has `command` of `instance` take in the accounts of the file the user
    /// picks here and answers what it answered, or `None` where the user
    /// picked none. The document goes from this
    /// app's Rust to that instance's, once: after a failure the user looks
    /// at the accounts before importing again.
    pub(crate) async fn import(
        &'static self,
        app: tauri::AppHandle,
        r: &Arc<Runtime>,
        instances: &crate::instances::Service,
        instance: &str,
        expected_revision: String,
        command: &'static str,
    ) -> Result<Option<Value>> {
        use tauri_plugin_dialog::DialogExt;
        let picked = tauri::async_runtime::spawn_blocking(move || {
            let Some(file) = app
                .dialog()
                .file()
                .set_title(crate::i18n::tr!("选择 Vela 导出的 {} 账号文件", self.app))
                .add_filter("JSON", &["json"])
                .blocking_pick_file()
            else {
                return Ok(None);
            };
            let path = file
                .into_path()
                .map_err(|_| err(code::PATH, "请选择本地 JSON 文件"))?;
            self.read(&path).map(Some)
        })
        .await
        .map_err(|_| err(code::IMPORT, "账号导入失败"))??;
        let Some(document) = picked else {
            return Ok(None);
        };
        let args = json!({ "document": document, "expectedRevision": expected_revision });
        crate::instances::on(instances, r, instance, command, args)
            .await
            .map(Some)
    }
}
