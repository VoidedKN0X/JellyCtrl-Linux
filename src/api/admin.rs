// SPDX-License-Identifier: GPL-3.0-only
//! The server dashboard's endpoints and models (AdminApi.kt, the admin part of Models.kt).
//! Settings objects stay raw JSON (serde_json::Value) so saving never drops a field this app
//! doesn't know.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::models::{SystemInfo, UserDto};
use super::{Client, Q};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ActivityLogEntry {
    pub id: i64,
    pub name: Option<String>,
    pub overview: Option<String>,
    pub short_overview: Option<String>,
    #[serde(rename = "Type")]
    pub kind: Option<String>,
    pub date: Option<String>,
    pub user_id: Option<String>,
    pub severity: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ActivityLogResult {
    pub items: Vec<ActivityLogEntry>,
    pub total_record_count: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TaskResult {
    pub start_time_utc: Option<String>,
    pub end_time_utc: Option<String>,
    pub status: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct TaskInfo {
    pub name: Option<String>,
    /// Idle, Cancelling, Running
    pub state: Option<String>,
    pub current_progress_percentage: Option<f64>,
    pub id: String,
    pub last_execution_result: Option<TaskResult>,
    pub description: Option<String>,
    pub category: Option<String>,
    pub is_hidden: bool,
    pub key: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PluginInfo {
    pub name: Option<String>,
    pub version: String,
    pub description: Option<String>,
    pub id: String,
    pub can_uninstall: bool,
    pub has_image: bool,
    /// Active, Restart, Deleted, Superceded, Malfunctioned, NotSupported, Disabled
    pub status: Option<String>,
}

impl Default for PluginInfo {
    fn default() -> Self {
        Self { name: None, version: String::new(), description: None, id: String::new(), can_uninstall: true, has_image: false, status: None }
    }
}

/// /Packages answers in camelCase.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackageVersion {
    pub version: String,
    pub changelog: Option<String>,
    pub target_abi: Option<String>,
    pub timestamp: Option<String>,
    pub repository_name: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct PackageInfo {
    pub name: String,
    pub description: Option<String>,
    pub overview: Option<String>,
    pub owner: Option<String>,
    pub category: Option<String>,
    pub guid: String,
    pub versions: Vec<PackageVersion>,
    pub image_url: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LogFile {
    pub date_created: Option<String>,
    pub date_modified: Option<String>,
    pub size: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct VirtualFolderInfo {
    pub name: Option<String>,
    pub locations: Vec<String>,
    pub collection_type: Option<String>,
    pub item_id: Option<String>,
    pub primary_image_item_id: Option<String>,
    pub refresh_progress: Option<f64>,
    pub refresh_status: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct FileSystemEntry {
    pub name: Option<String>,
    pub path: String,
    /// File, Directory, NetworkComputer, NetworkShare
    #[serde(rename = "Type")]
    pub kind: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct DeviceInfo {
    pub id: Option<String>,
    pub name: Option<String>,
    pub custom_name: Option<String>,
    pub app_name: Option<String>,
    pub app_version: Option<String>,
    pub last_user_name: Option<String>,
    pub last_user_id: Option<String>,
    pub date_last_activity: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct DeviceInfoResult {
    items: Vec<DeviceInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AuthenticationInfo {
    pub id: i64,
    pub access_token: String,
    pub device_id: Option<String>,
    pub app_name: Option<String>,
    pub device_name: Option<String>,
    pub date_created: Option<String>,
    pub is_active: bool,
}

impl Default for AuthenticationInfo {
    fn default() -> Self {
        Self { id: 0, access_token: String::new(), device_id: None, app_name: None, device_name: None, date_created: None, is_active: true }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct AuthenticationInfoResult {
    items: Vec<AuthenticationInfo>,
}

// ---------- request bodies (functions, so the tests can compare them with Android's) ----------

pub fn create_user_body(name: &str, password: &str) -> Value {
    json!({"Name": name, "Password": password})
}

pub fn add_virtual_folder_body(paths: &[String]) -> Value {
    json!({
        "LibraryOptions": {
            "PathInfos": paths.iter().map(|p| json!({"Path": p})).collect::<Vec<_>>(),
            "EnableRealtimeMonitor": true,
            "EnableChapterImageExtraction": false,
            "EnableTrickplayImageExtraction": false,
        }
    })
}

pub fn add_library_path_body(name: &str, path: &str) -> Value {
    json!({"Name": name, "PathInfo": {"Path": path}})
}

/// `obj` with `key` set to `value`; every other field kept (JsonObject.with).
pub fn with(obj: &Value, key: &str, value: Value) -> Value {
    let mut o = obj.clone();
    if !o.is_object() {
        o = json!({});
    }
    o.as_object_mut().unwrap().insert(key.to_string(), value);
    o
}

/// `now` (read from the server just before saving) with what the user changed between `shown` and
/// `edited`. Everything else stays as it is on the server now, also what changed there meanwhile and
/// the fields this app doesn't know. An answer without the object (`shown` or `now`) is an error:
/// saving without it would post an almost empty one, and the rest would be lost.
pub fn merged(shown: &Value, edited: &Value, now: &Value) -> Result<Value> {
    let (Some(shown), Some(edited), Some(now)) = (shown.as_object(), edited.as_object(), now.as_object()) else {
        return Err(incomplete());
    };
    let mut out = now.clone();
    for (key, v) in edited {
        let old = shown.get(key);
        if old == Some(v) {
            continue;
        }
        // The libraries a user may see are ticked one by one: only those that were changed.
        let v = match (key.as_str(), v.as_array(), now.get(key).and_then(Value::as_array)) {
            ("EnabledFolders", Some(edited), Some(now)) => {
                let empty = vec![];
                let old = old.and_then(Value::as_array).unwrap_or(&empty);
                let mut list: Vec<Value> = now.iter().filter(|x| edited.contains(x) || !old.contains(x)).cloned().collect();
                list.extend(edited.iter().filter(|x| !old.contains(x) && !now.contains(x)).cloned());
                Value::Array(list)
            }
            _ => v.clone(),
        };
        out.insert(key.clone(), v);
    }
    Ok(Value::Object(out))
}

/// The general settings as they are sent: the days the activity log is kept, when they aren't set, as null. The server
/// leaves them out of its answer then, but takes a missing number for its usual 30 days.
fn with_unset_days(config: &Value) -> Value {
    let mut c = config.clone();
    if let Some(m) = c.as_object_mut() {
        m.entry("ActivityLogRetentionDays").or_insert(Value::Null);
    }
    c
}

/// Held while something is read, changed and written back whole: one at a time, or a second change
/// read before the first was written would take that one back.
pub async fn saving() -> tokio::sync::MutexGuard<'static, ()> {
    static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    TURN.lock().await
}

/// The server left out what was to be saved.
pub fn incomplete() -> anyhow::Error {
    anyhow::Error::new(crate::ui::util::Message(crate::i18n::t("The server's answer was incomplete, so nothing was saved.").into()))
}

impl Client {
    // ---------- system ----------

    pub async fn system_info(&self) -> Result<SystemInfo> {
        self.get("System/Info", &Q::new()).await
    }
    pub async fn restart_server(&self) -> Result<()> {
        self.post_unit("System/Restart", &Q::new(), None).await
    }
    pub async fn shutdown_server(&self) -> Result<()> {
        self.post_unit("System/Shutdown", &Q::new(), None).await
    }
    pub async fn server_config(&self) -> Result<Value> {
        self.get("System/Configuration", &Q::new()).await
    }
    pub async fn save_server_config(&self, config: &Value) -> Result<()> {
        self.post_unit("System/Configuration", &Q::new(), Some(&with_unset_days(config))).await
    }
    /// Named sections: "encoding", "network", "branding", "livetv", "metadata", "xbmcmetadata".
    pub async fn named_config(&self, key: &str) -> Result<Value> {
        self.get(&format!("System/Configuration/{key}"), &Q::new()).await
    }
    pub async fn save_named_config(&self, key: &str, config: &Value) -> Result<()> {
        self.post_unit(&format!("System/Configuration/{key}"), &Q::new(), Some(config)).await
    }
    pub async fn activity_log(&self, start_index: i32, limit: i32) -> Result<ActivityLogResult> {
        self.get("System/ActivityLog/Entries", &Q::new().s("startIndex", start_index).s("limit", limit)).await
    }
    pub async fn server_logs(&self) -> Result<Vec<LogFile>> {
        self.get("System/Logs", &Q::new()).await
    }
    pub async fn server_log(&self, name: &str) -> Result<String> {
        self.get_text("System/Logs/Log", &Q::new().s("name", name)).await
    }

    // ---------- users ----------

    pub async fn all_users(&self) -> Result<Vec<UserDto>> {
        self.get("Users", &Q::new()).await
    }
    pub async fn user_raw(&self, id: &str) -> Result<Value> {
        self.get(&format!("Users/{id}"), &Q::new()).await
    }
    pub async fn create_user(&self, name: &str, password: &str) -> Result<UserDto> {
        self.post("Users/New", &Q::new(), Some(&create_user_body(name, password))).await
    }
    pub async fn delete_user(&self, id: &str) -> Result<()> {
        self.delete_unit(&format!("Users/{id}"), &Q::new()).await
    }
    pub async fn update_user_policy(&self, id: &str, policy: &Value) -> Result<()> {
        self.post_unit(&format!("Users/{id}/Policy"), &Q::new(), Some(policy)).await
    }
    /// Rename etc.: sends the whole user object back.
    pub async fn update_user(&self, id: &str, user: &Value) -> Result<()> {
        self.post_unit("Users", &Q::new().s("userId", id), Some(user)).await
    }
    /// Saves a user's name (when `name` is given) and what changed in the rights, both put into the
    /// user as the server has it now. Nothing is written unless that answer is complete.
    pub async fn save_user(&self, id: &str, name: Option<&str>, shown: &Value, edited: &Value) -> Result<()> {
        let _turn = saving().await;
        let user = self.user_raw(id).await?;
        let now = user.get("Policy").unwrap_or(&Value::Null);
        let policy = merged(shown, edited, now)?;
        if let Some(name) = name {
            // (The server takes the user's own settings from this one too.)
            if !user.get("Configuration").is_some_and(Value::is_object) {
                return Err(incomplete());
            }
            self.update_user(id, &with(&user, "Name", json!(name))).await?;
        }
        if policy != *now {
            self.update_user_policy(id, &policy).await?;
        }
        Ok(())
    }
    /// Resets first (so no current password is needed), then sets the new one ("" removes it).
    pub async fn admin_set_password(&self, id: &str, new_password: &str) -> Result<()> {
        self.post_unit("Users/Password", &Q::new().s("userId", id), Some(&json!({"ResetPassword": true}))).await?;
        if !new_password.is_empty() {
            self.post_unit("Users/Password", &Q::new().s("userId", id), Some(&json!({"CurrentPw": "", "NewPw": new_password}))).await?;
        }
        Ok(())
    }

    // ---------- libraries ----------

    pub async fn virtual_folders(&self) -> Result<Vec<VirtualFolderInfo>> {
        self.get("Library/VirtualFolders", &Q::new()).await
    }
    pub async fn add_virtual_folder(&self, name: &str, collection_type: Option<&str>, paths: &[String]) -> Result<()> {
        let q = Q::new().s("name", name).opt("collectionType", collection_type).s("refreshLibrary", true);
        self.post_unit("Library/VirtualFolders", &q, Some(&add_virtual_folder_body(paths))).await
    }
    pub async fn remove_virtual_folder(&self, name: &str) -> Result<()> {
        self.delete_unit("Library/VirtualFolders", &Q::new().s("name", name).s("refreshLibrary", true)).await
    }
    pub async fn rename_virtual_folder(&self, name: &str, new_name: &str) -> Result<()> {
        self.post_unit("Library/VirtualFolders/Name", &Q::new().s("name", name).s("newName", new_name).s("refreshLibrary", true), None).await
    }
    pub async fn add_library_path(&self, name: &str, path: &str) -> Result<()> {
        self.post_unit("Library/VirtualFolders/Paths", &Q::new().s("refreshLibrary", true), Some(&add_library_path_body(name, path))).await
    }
    pub async fn remove_library_path(&self, name: &str, path: &str) -> Result<()> {
        self.delete_unit("Library/VirtualFolders/Paths", &Q::new().s("name", name).s("path", path).s("refreshLibrary", true)).await
    }
    pub async fn scan_all_libraries(&self) -> Result<()> {
        self.post_unit("Library/Refresh", &Q::new(), None).await
    }
    pub async fn drives(&self) -> Result<Vec<FileSystemEntry>> {
        self.get("Environment/Drives", &Q::new()).await
    }
    pub async fn directory_contents(&self, path: &str) -> Result<Vec<FileSystemEntry>> {
        self.get("Environment/DirectoryContents", &Q::new().s("path", path).s("includeDirectories", true).s("includeFiles", false)).await
    }
    /// The folder above `path`, worked out by the server (Windows or Unix paths).
    pub async fn parent_path(&self, path: &str) -> Option<String> {
        let t = self.get_text("Environment/ParentPath", &Q::new().s("path", path)).await.ok()?;
        Some(t.trim_matches(|c: char| c == '"' || c == ' ' || c == '\n').to_string()).filter(|s| !s.is_empty())
    }

    // ---------- scheduled tasks ----------

    pub async fn scheduled_tasks(&self) -> Result<Vec<TaskInfo>> {
        self.get("ScheduledTasks", &Q::new().s("isHidden", false)).await
    }
    pub async fn start_task(&self, id: &str) -> Result<()> {
        self.post_unit(&format!("ScheduledTasks/Running/{id}"), &Q::new(), None).await
    }
    pub async fn stop_task(&self, id: &str) -> Result<()> {
        self.delete_unit(&format!("ScheduledTasks/Running/{id}"), &Q::new()).await
    }

    // ---------- plugins ----------

    pub async fn plugins(&self) -> Result<Vec<PluginInfo>> {
        self.get("Plugins", &Q::new()).await
    }
    pub async fn enable_plugin(&self, p: &PluginInfo) -> Result<()> {
        self.post_unit(&format!("Plugins/{}/{}/Enable", p.id, p.version), &Q::new(), None).await
    }
    pub async fn disable_plugin(&self, p: &PluginInfo) -> Result<()> {
        self.post_unit(&format!("Plugins/{}/{}/Disable", p.id, p.version), &Q::new(), None).await
    }
    pub async fn uninstall_plugin(&self, p: &PluginInfo) -> Result<()> {
        self.delete_unit(&format!("Plugins/{}/{}", p.id, p.version), &Q::new()).await
    }
    pub async fn packages(&self) -> Result<Vec<PackageInfo>> {
        self.get("Packages", &Q::new()).await
    }
    pub async fn install_package(&self, pkg: &PackageInfo, version: &str) -> Result<()> {
        // The name is one path segment (Client::url encodes it; a "/" in it would split it).
        let name = pkg.name.replace('/', " ");
        self.post_unit(&format!("Packages/Installed/{name}"), &Q::new().s("assemblyGuid", &pkg.guid).s("version", version), None).await
    }

    // ---------- devices & keys ----------

    pub async fn devices(&self) -> Result<Vec<DeviceInfo>> {
        Ok(self.get::<DeviceInfoResult>("Devices", &Q::new()).await?.items)
    }
    pub async fn delete_device(&self, id: &str) -> Result<()> {
        self.delete_unit("Devices", &Q::new().s("id", id)).await
    }
    pub async fn api_keys(&self) -> Result<Vec<AuthenticationInfo>> {
        Ok(self.get::<AuthenticationInfoResult>("Auth/Keys", &Q::new()).await?.items)
    }
    pub async fn create_api_key(&self, app: &str) -> Result<()> {
        self.post_unit("Auth/Keys", &Q::new().s("app", app), None).await
    }
    pub async fn revoke_api_key(&self, key: &str) -> Result<()> {
        self.delete_unit(&format!("Auth/Keys/{key}"), &Q::new()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saving_changes_only_what_was_changed() {
        let shown = json!({"IsAdministrator": false, "EnableAllFolders": false, "MaxActiveSessions": 2, "EnabledFolders": ["a", "b"], "Future": {"x": 1}});
        let mut edited = shown.clone();
        edited["MaxActiveSessions"] = json!(3);
        edited["EnabledFolders"] = json!(["b", "c"]);
        // Meanwhile: made an administrator, given library d, and a field this app has never seen.
        let now = json!({"IsAdministrator": true, "EnableAllFolders": false, "MaxActiveSessions": 2, "EnabledFolders": ["a", "b", "d"], "Future": {"x": 2}, "New": [1]});
        let m = merged(&shown, &edited, &now).unwrap();
        assert_eq!(m, json!({"IsAdministrator": true, "EnableAllFolders": false, "MaxActiveSessions": 3, "EnabledFolders": ["b", "d", "c"], "Future": {"x": 2}, "New": [1]}));
        // Nothing changed here: as it is on the server.
        assert_eq!(merged(&shown, &shown, &now).unwrap(), now);
    }

    #[test]
    fn an_answer_without_the_object_saves_nothing() {
        let full = json!({"IsAdministrator": true});
        for none in [Value::Null, json!([]), json!("x")] {
            assert!(merged(&full, &full, &none).is_err());
            assert!(merged(&none, &full, &full).is_err());
            assert!(merged(&none, &none, &full).is_err());
        }
    }

    #[test]
    fn the_log_days_stay_unset() {
        assert_eq!(with_unset_days(&json!({"ServerName": "a"})), json!({"ServerName": "a", "ActivityLogRetentionDays": null}));
        for v in [json!(null), json!(0), json!(30)] {
            let c = json!({"ActivityLogRetentionDays": v});
            assert_eq!(with_unset_days(&c), c);
        }
    }

    #[test]
    fn bodies_match_android() {
        assert_eq!(create_user_body("anna", "pw"), json!({"Name": "anna", "Password": "pw"}));
        assert_eq!(
            add_virtual_folder_body(&["/media/films".into()]),
            json!({"LibraryOptions": {"PathInfos": [{"Path": "/media/films"}], "EnableRealtimeMonitor": true, "EnableChapterImageExtraction": false, "EnableTrickplayImageExtraction": false}})
        );
        assert_eq!(add_library_path_body("Films", "/m"), json!({"Name": "Films", "PathInfo": {"Path": "/m"}}));
    }

    #[test]
    fn with_keeps_other_fields() {
        let o = json!({"A": 1, "Nested": {"X": [1, 2]}, "B": "b"});
        assert_eq!(with(&o, "A", json!(2)), json!({"A": 2, "Nested": {"X": [1, 2]}, "B": "b"}));
    }

    #[test]
    fn urls_and_packages() {
        let c = Client::new("https://x.example/jf", Some("t".into()), Some("u".into()), "d");
        assert_eq!(c.url("Packages/Installed/Open Subtitles", &Q::new().s("assemblyGuid", "g").s("version", "1.0")), "https://x.example/jf/Packages/Installed/Open%20Subtitles?assemblyGuid=g&version=1.0");
        assert_eq!(
            c.url("Library/VirtualFolders/Paths", &Q::new().s("name", "My Films").s("path", "/a b").s("refreshLibrary", true)),
            "https://x.example/jf/Library/VirtualFolders/Paths?name=My+Films&path=%2Fa+b&refreshLibrary=true"
        );
        let pkgs: Vec<PackageInfo> = serde_json::from_str(r#"[{"name":"N","guid":"g","versions":[{"version":"1","targetAbi":"10.9"}]}]"#).unwrap();
        assert_eq!(pkgs[0].versions[0].target_abi.as_deref(), Some("10.9"));
    }
}
