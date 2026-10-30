//! 空间视图缓存：模型管理 / 大文件扫描结果持久化到应用数据目录。
//! 下次启动秒开上次结果；界面明确标注扫描时间，更新由用户手动触发。
//! 与 scan-cache（磁盘透视）同范式：缓存失败静默，不影响主流程。

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::Manager;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SpaceCache<T> {
    /// 缓存格式版本；结构变化时 bump，旧缓存自动失效并重扫。
    pub version: u32,
    /// 扫描完成时刻（Unix 秒）。
    pub scanned_at: u64,
    pub data: T,
}

const SPACE_CACHE_VERSION: u32 = 1;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_file(app: &tauri::AppHandle, name: &str) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?;
    Some(dir.join(format!("space-cache-{name}.json")))
}

/// 保存空间视图结果（失败静默）。
pub fn save<T: Serialize>(app: &tauri::AppHandle, name: &str, data: &T) {
    let Some(file) = cache_file(app, name) else {
        return;
    };
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let cache = SpaceCache {
        version: SPACE_CACHE_VERSION,
        scanned_at: now_secs(),
        data,
    };
    if let Ok(json) = serde_json::to_vec(&cache) {
        let _ = std::fs::write(&file, json);
    }
}

/// 读取缓存；不存在、损坏或版本不符时返回 None（由界面回到待扫描状态）。
pub fn load<T: DeserializeOwned>(app: &tauri::AppHandle, name: &str) -> Option<SpaceCache<T>> {
    let file = cache_file(app, name)?;
    let bytes = std::fs::read(&file).ok()?;
    let cache = serde_json::from_slice::<SpaceCache<T>>(&bytes).ok()?;
    if cache.version != SPACE_CACHE_VERSION {
        return None;
    }
    Some(cache)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_cache_roundtrip_via_json() {
        let cache = SpaceCache {
            version: SPACE_CACHE_VERSION,
            scanned_at: 1234567890,
            data: vec!["C:\\a.bin".to_string(), "D:\\b.bin".to_string()],
        };
        let json = serde_json::to_string(&cache).unwrap();
        let back: SpaceCache<Vec<String>> = serde_json::from_str(&json).unwrap();
        assert_eq!(back.version, SPACE_CACHE_VERSION);
        assert_eq!(back.scanned_at, 1234567890);
        assert_eq!(back.data.len(), 2);
    }

    #[test]
    fn old_cache_without_version_is_rejected() {
        let old = r#"{"scannedAt":1,"data":[]}"#;
        assert!(serde_json::from_str::<SpaceCache<Vec<String>>>(old).is_err());
    }
}
