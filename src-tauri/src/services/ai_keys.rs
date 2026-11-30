//! AI 密钥索引及密钥均保存在系统凭据库，旧版单密钥保持原位。
use crate::error::AppError;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const SERVICE: &str = "QuantaNote/ai-summary";
const INDEX_ACCOUNT: &str = "api-key-index-v1";
const LEGACY_ID: &str = "api-key";
static KEY_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Serialize, Deserialize)]
pub struct KeyInfo {
    pub id: String,
    pub name: String,
    pub active: bool,
}

fn entry(account: &str) -> Result<keyring::Entry, AppError> {
    keyring::Entry::new(SERVICE, account)
        .map_err(|e| AppError::Io(format!("无法访问 AI 凭据库: {e}")))
}
fn password(account: &str) -> Result<Option<String>, AppError> {
    match entry(account)?.get_password() {
        Ok(value) if !value.trim().is_empty() => Ok(Some(value)),
        Ok(_) | Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(AppError::Io(format!("读取 AI 凭据失败: {e}"))),
    }
}
trait KeyStore {
    fn get(&self, account: &str) -> Result<Option<String>, AppError>;
    fn set(&self, account: &str, value: &str) -> Result<(), AppError>;
    fn delete(&self, account: &str) -> Result<(), AppError>;
}
struct SystemStore;
impl KeyStore for SystemStore {
    fn get(&self, account: &str) -> Result<Option<String>, AppError> {
        password(account)
    }
    fn set(&self, account: &str, value: &str) -> Result<(), AppError> {
        entry(account)?
            .set_password(value)
            .map_err(|e| AppError::Io(format!("保存 AI 凭据失败: {e}")))
    }
    fn delete(&self, account: &str) -> Result<(), AppError> {
        entry(account)?
            .delete_credential()
            .map_err(|e| AppError::Io(format!("删除 AI 凭据失败: {e}")))
    }
}
fn read_index(store: &impl KeyStore) -> Result<Vec<KeyInfo>, AppError> {
    match store.get(INDEX_ACCOUNT)? {
        Some(raw) => {
            serde_json::from_str(&raw).map_err(|e| AppError::Io(format!("读取密钥列表失败: {e}")))
        }
        None => Ok(if store.get(LEGACY_ID)?.is_some() {
            vec![KeyInfo {
                id: LEGACY_ID.into(),
                name: "原有密钥".into(),
                active: true,
            }]
        } else {
            vec![]
        }),
    }
}
fn write_index(store: &impl KeyStore, keys: &[KeyInfo]) -> Result<(), AppError> {
    let json = serde_json::to_string(keys).map_err(|e| AppError::Io(e.to_string()))?;
    // Windows 凭据管理器限制单条凭据大小；在写入前给出明确错误。
    if json.encode_utf16().count() > 1200 {
        return Err(AppError::Validation(
            "密钥名称总长度过长，请缩短名称后重试".into(),
        ));
    }
    store.set(INDEX_ACCOUNT, &json)
}
pub fn list() -> Result<Vec<KeyInfo>, AppError> {
    let _guard = KEY_LOCK.lock().map_err(|e| AppError::Io(e.to_string()))?;
    read_index(&SystemStore)
}
pub fn active_key() -> Result<Option<String>, AppError> {
    let _guard = KEY_LOCK.lock().map_err(|e| AppError::Io(e.to_string()))?;
    active_with(&SystemStore)
}
fn active_with(store: &impl KeyStore) -> Result<Option<String>, AppError> {
    let keys = read_index(store)?;
    match keys.iter().find(|key| key.active) {
        Some(key) => store.get(&key.id),
        None => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
    };
    #[derive(Default)]
    struct MemoryStore {
        values: RefCell<HashMap<String, String>>,
        fail_index_write: Cell<bool>,
    }
    impl KeyStore for MemoryStore {
        fn get(&self, account: &str) -> Result<Option<String>, AppError> {
            Ok(self.values.borrow().get(account).cloned())
        }
        fn set(&self, account: &str, value: &str) -> Result<(), AppError> {
            if account == INDEX_ACCOUNT && self.fail_index_write.get() {
                return Err(AppError::Io("test failure".into()));
            }
            self.values
                .borrow_mut()
                .insert(account.into(), value.into());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), AppError> {
            self.values.borrow_mut().remove(account);
            Ok(())
        }
    }
    #[test]
    fn legacy_key_add_switch_and_delete() {
        let store = MemoryStore::default();
        store.set(LEGACY_ID, "legacy-secret").unwrap();
        assert_eq!(
            active_with(&store).unwrap().as_deref(),
            Some("legacy-secret")
        );
        add_with(&store, "备用".into(), "new-secret".into()).unwrap();
        assert!(!store
            .get(INDEX_ACCOUNT)
            .unwrap()
            .unwrap()
            .contains("new-secret"));
        let keys = read_index(&store).unwrap();
        assert_eq!(keys.len(), 2);
        let new_id = keys[1].id.clone();
        assert_eq!(active_with(&store).unwrap().as_deref(), Some("new-secret"));
        select_with(&store, LEGACY_ID.into()).unwrap();
        assert_eq!(
            active_with(&store).unwrap().as_deref(),
            Some("legacy-secret")
        );
        remove_with(&store, LEGACY_ID.into()).unwrap();
        assert_eq!(active_with(&store).unwrap().as_deref(), Some("new-secret"));
        remove_with(&store, new_id).unwrap();
        assert!(read_index(&store).unwrap().is_empty());
        assert!(active_with(&store).unwrap().is_none());
    }
    #[test]
    fn index_write_failure_does_not_lose_existing_secret() {
        let store = MemoryStore::default();
        store.set(LEGACY_ID, "legacy-secret").unwrap();
        store.fail_index_write.set(true);
        assert!(add_with(&store, "备用".into(), "new-secret".into()).is_err());
        assert_eq!(store.values.borrow().len(), 1);
        assert!(remove_with(&store, LEGACY_ID.into()).is_err());
        assert_eq!(
            active_with(&store).unwrap().as_deref(),
            Some("legacy-secret")
        );
    }
    #[test]
    fn corrupt_index_does_not_overwrite_legacy_key() {
        let store = MemoryStore::default();
        store.set(LEGACY_ID, "legacy-secret").unwrap();
        store.set(INDEX_ACCOUNT, "invalid").unwrap();
        assert!(add_with(&store, "备用".into(), "new-secret".into()).is_err());
        assert_eq!(
            store.get(LEGACY_ID).unwrap().as_deref(),
            Some("legacy-secret")
        );
        assert_eq!(store.values.borrow().len(), 2);
    }
    #[test]
    fn legacy_commands_change_only_the_active_key() {
        let store = MemoryStore::default();
        store.set(LEGACY_ID, "original").unwrap();
        add_with(&store, "备用".into(), "second".into()).unwrap();
        replace_active_with(&store, "updated".into()).unwrap();
        assert_eq!(active_with(&store).unwrap().as_deref(), Some("updated"));
        assert_eq!(store.get(LEGACY_ID).unwrap().as_deref(), Some("original"));
        clear_active_with(&store).unwrap();
        assert_eq!(active_with(&store).unwrap().as_deref(), Some("original"));
    }
}
pub fn add(name: String, secret: String) -> Result<(), AppError> {
    let _guard = KEY_LOCK.lock().map_err(|e| AppError::Io(e.to_string()))?;
    add_with(&SystemStore, name, secret)
}

// 兼容旧的单密钥命令：更新当前密钥，空列表时创建一项。
pub fn replace_active(secret: String) -> Result<(), AppError> {
    let _guard = KEY_LOCK.lock().map_err(|e| AppError::Io(e.to_string()))?;
    replace_active_with(&SystemStore, secret)
}
fn replace_active_with(store: &impl KeyStore, secret: String) -> Result<(), AppError> {
    let secret = secret.trim();
    if secret.is_empty() {
        return Err(AppError::Validation("AI API Key 不能为空".into()));
    }
    let keys = read_index(store)?;
    match keys.iter().find(|key| key.active) {
        Some(key) => store.set(&key.id, secret),
        None => add_with(store, "默认密钥".into(), secret.to_string()),
    }
}

pub fn clear_active() -> Result<(), AppError> {
    let _guard = KEY_LOCK.lock().map_err(|e| AppError::Io(e.to_string()))?;
    clear_active_with(&SystemStore)
}
fn clear_active_with(store: &impl KeyStore) -> Result<(), AppError> {
    match read_index(store)?.into_iter().find(|key| key.active) {
        Some(key) => remove_with(store, key.id),
        None => Ok(()),
    }
}
fn add_with(store: &impl KeyStore, name: String, secret: String) -> Result<(), AppError> {
    let name = name.trim();
    let secret = secret.trim();
    if name.is_empty()
        || name.chars().count() > 60
        || name.chars().any(char::is_control)
        || secret.is_empty()
    {
        return Err(AppError::Validation(
            "请输入有效的密钥名称和 API Key".into(),
        ));
    }
    let mut keys = read_index(store)?;
    if keys.len() >= 20 {
        return Err(AppError::Validation("最多保存 20 个 API Key".into()));
    }
    let id = format!("api-key-{}", uuid::Uuid::new_v4());
    store.set(&id, secret)?;
    for key in &mut keys {
        key.active = false;
    }
    keys.push(KeyInfo {
        id: id.clone(),
        name: name.to_string(),
        active: true,
    });
    if let Err(error) = write_index(store, &keys) {
        let _ = store.delete(&id);
        return Err(error);
    }
    Ok(())
}
pub fn select(id: String) -> Result<(), AppError> {
    let _guard = KEY_LOCK.lock().map_err(|e| AppError::Io(e.to_string()))?;
    select_with(&SystemStore, id)
}
fn select_with(store: &impl KeyStore, id: String) -> Result<(), AppError> {
    let mut keys = read_index(store)?;
    if !keys.iter().any(|key| key.id == id) {
        return Err(AppError::NotFound("密钥不存在".into()));
    }
    if store.get(&id)?.is_none() {
        return Err(AppError::NotFound("系统凭据库中没有该密钥".into()));
    }
    for key in &mut keys {
        key.active = key.id == id;
    }
    write_index(store, &keys)
}
pub fn remove(id: String) -> Result<(), AppError> {
    let _guard = KEY_LOCK.lock().map_err(|e| AppError::Io(e.to_string()))?;
    remove_with(&SystemStore, id)
}
fn remove_with(store: &impl KeyStore, id: String) -> Result<(), AppError> {
    let mut keys = read_index(store)?;
    let position = keys
        .iter()
        .position(|key| key.id == id)
        .ok_or_else(|| AppError::NotFound("密钥不存在".into()))?;
    let old_secret = store.get(&id)?;
    if old_secret.is_some() {
        store.delete(&id)?;
    }
    let was_active = keys.remove(position).active;
    if was_active {
        if let Some(first) = keys.first_mut() {
            first.active = true;
        }
    }
    if let Err(error) = write_index(store, &keys) {
        if let Some(secret) = old_secret {
            if let Err(restore_error) = store.set(&id, &secret) {
                return Err(AppError::Io(format!(
                    "保存密钥列表失败，且恢复原密钥失败: {restore_error}"
                )));
            }
        }
        return Err(error);
    }
    Ok(())
}
