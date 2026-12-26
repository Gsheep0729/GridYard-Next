// SPDX-License-Identifier: MIT OR Apache-2.0
//! §6-6 封闭键集偏好与 §6-7 零秘密备份 / 导入防御（`03` §3.4、§3.5、§6）。
//!
//! - 12 个键构成封闭集合：未知键既不能经 API 写入，也不会出现在导出里，但库中被未来版本写入的
//!   未知键原样保留、不被覆盖或删除；
//! - 备份只含 `transfer_sessions` / `transfer_items` / `chat_messages` 与 6 个可导出偏好键：
//!   私钥、身份密钥、PIN/Token、信任锚点（钉扎公钥）、对端展示缓存、设备名、接收目录一律不出现在
//!   导出文件的任何位置；
//! - 导入防御：`schema_version`、敏感键名（任意层级）、严格模型、行级与引用完整性、`64 MiB` 上限。

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "集成测试代码"
)]

mod common;

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use common::*;
use gridyard_storage::{
    AddedSkipped, Appearance, BackupDocument, BackupPreferences, MAX_BACKUP_IMPORT_BYTES,
    MaterialMode, Motion, NotificationPrivacy, PreferenceKey, PreferenceValue, RetentionPathPolicy,
    SENSITIVE_KEY_MARKERS, Storage, StorageError, TrustState, write_backup_file,
};
use serde_json::{Value, json};

/// `03` §3.4 表序的 17 个封闭键名。
const FROZEN_KEYS: [&str; 17] = [
    "receive_dir",
    "resume_quota_bytes",
    "resume_ttl_hours",
    "compat_publish_mode",
    "material_mode",
    "appearance",
    "motion",
    "unknown_retention_path_policy",
    "notification_privacy",
    "device_name",
    "web_portal_enabled",
    "web_portal_port",
    "listen_port",
    "presence_auto_refresh",
    "coord_server_enabled",
    "coord_server_addr",
    "coord_partition",
];

/// 其中可导出的 6 个键。
const EXPORTED_KEYS: [&str; 6] = [
    "resume_quota_bytes",
    "resume_ttl_hours",
    "material_mode",
    "appearance",
    "motion",
    "notification_privacy",
];

/// 被放进应用数据目录各处、绝不允许出现在备份里的字符串。
const SECRET_STRINGS: [&str; 25] = [
    "coord_server_enabled",
    "coord_server_addr",
    "coord_partition",
    "auth_token",
    "test-lab",
    "PIN-123456",
    "secret-vault",
    "token-device-9911",
    "654321",
    "8f7e6d5c4b3a2f1e",
    "SECRETKEYMATERIAL",
    "part-secret-777",
    "tls-secret",
    "ab01ab01ab01ab01",
    "ef03ef03ef03ef03",
    "1234123412341234",
    "future_key",
    "web_portal",
    "device_name",
    "receive_dir",
    "compat_publish_mode",
    "unknown_retention_path_policy",
    "peers_cache",
    "secrets.json",
    "identity.ed25519",
];

/// 每个键的样例值（`resume_quota_bytes` 取 `u64::MAX` 以验证十进制字符串口径）。
fn sample(key: PreferenceKey) -> PreferenceValue {
    match key {
        PreferenceKey::ReceiveDir => PreferenceValue::ReceiveDir(
            std::env::temp_dir()
                .join("secret-vault/接收")
                .to_string_lossy()
                .into_owned(),
        ),
        PreferenceKey::ResumeQuotaBytes => PreferenceValue::ResumeQuotaBytes(u64::MAX),
        PreferenceKey::ResumeTtlHours => PreferenceValue::ResumeTtlHours(8760),
        PreferenceKey::CompatPublishMode => PreferenceValue::CompatPublishMode(true),
        PreferenceKey::MaterialMode => PreferenceValue::MaterialMode(MaterialMode::Glass),
        PreferenceKey::Appearance => PreferenceValue::Appearance(Appearance::Dark),
        PreferenceKey::Motion => PreferenceValue::Motion(Motion::Reduced),
        PreferenceKey::UnknownRetentionPathPolicy => {
            PreferenceValue::UnknownRetentionPathPolicy(RetentionPathPolicy::Ask)
        }
        PreferenceKey::NotificationPrivacy => {
            PreferenceValue::NotificationPrivacy(NotificationPrivacy::ShowSenderAndCount)
        }
        PreferenceKey::DeviceName => PreferenceValue::DeviceName("token-device-9911".to_owned()),
        PreferenceKey::WebPortalEnabled => PreferenceValue::WebPortalEnabled(true),
        PreferenceKey::WebPortalPort => PreferenceValue::WebPortalPort(9443),
        PreferenceKey::ListenPort => PreferenceValue::ListenPort(35200),
        PreferenceKey::PresenceAutoRefresh => PreferenceValue::PresenceAutoRefresh(true),
        PreferenceKey::CoordServerEnabled => PreferenceValue::CoordServerEnabled(true),
        PreferenceKey::CoordServerAddr => PreferenceValue::CoordServerAddr("[::1]:9000".to_owned()),
        PreferenceKey::CoordPartition => PreferenceValue::CoordPartition("test-lab".to_owned()),
    }
}

fn sample_preferences() -> BackupPreferences {
    BackupPreferences {
        resume_quota_bytes: Some(u64::MAX),
        resume_ttl_hours: Some(8760),
        material_mode: Some("glass".to_owned()),
        appearance: Some("dark".to_owned()),
        motion: Some("reduced".to_owned()),
        notification_privacy: Some("show_sender_and_count".to_owned()),
    }
}

fn sorted_keys(value: &Value) -> BTreeSet<String> {
    value
        .as_object()
        .expect("must be an object")
        .keys()
        .cloned()
        .collect()
}

/// 递归收集 JSON 中全部对象键名。
fn collect_keys(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                out.push(key.clone());
                collect_keys(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_keys(item, out);
            }
        }
        _ => {}
    }
}

#[tokio::test]
async fn seventeen_keys_form_a_closed_set_that_round_trips_and_persists() {
    // 键名、顺序与可导出标记逐项等于冻结规格
    assert_eq!(PreferenceKey::ALL.len(), 17);
    let names: Vec<&str> = PreferenceKey::ALL.iter().map(|key| key.as_str()).collect();
    assert_eq!(names, FROZEN_KEYS);
    for (index, key) in PreferenceKey::ALL.into_iter().enumerate() {
        assert_eq!(PreferenceKey::parse(FROZEN_KEYS[index]), Some(key));
        assert_eq!(
            key.is_exported(),
            EXPORTED_KEYS.contains(&FROZEN_KEYS[index])
        );
        let value = sample(key);
        assert_eq!(value.key(), key);
    }
    // 封闭集合之外的名字一律不识别
    for unknown in [
        "web_portal_pin",
        "Receive_Dir",
        "",
        "device",
        "resume_quota",
    ] {
        assert_eq!(PreferenceKey::parse(unknown), None);
    }

    let dir = TempDir::new("prefs");
    let (storage, _) = open(dir.path());
    let history = storage.history();

    // 未设置 → None（由上层套用规格默认值）
    for key in PreferenceKey::ALL {
        assert_eq!(history.get_preference(key).await.unwrap(), None);
    }

    // 12 个键逐一写入、读回
    for key in PreferenceKey::ALL {
        history.set_preference(sample(key)).await.unwrap();
        assert_eq!(
            history.get_preference(key).await.unwrap(),
            Some(sample(key))
        );
    }
    // 覆盖写
    history
        .set_preference(PreferenceValue::Appearance(Appearance::Light))
        .await
        .unwrap();
    assert_eq!(
        history
            .get_preference(PreferenceKey::Appearance)
            .await
            .unwrap(),
        Some(PreferenceValue::Appearance(Appearance::Light))
    );
    history
        .set_preference(sample(PreferenceKey::Appearance))
        .await
        .unwrap();

    // 越界值在 Rust 侧即被拒绝（不依赖数据库约束）
    let invalid = [
        PreferenceValue::ResumeTtlHours(0),
        PreferenceValue::ResumeTtlHours(8761),
        PreferenceValue::ReceiveDir("relative/path".to_owned()),
        PreferenceValue::ReceiveDir(String::new()),
        PreferenceValue::DeviceName(String::new()),
        PreferenceValue::DeviceName("x".repeat(65)),
        PreferenceValue::DeviceName("bad\u{0001}name".to_owned()),
        PreferenceValue::WebPortalPort(1023),
        PreferenceValue::ListenPort(1023),
    ];
    for value in invalid {
        let error = history.set_preference(value).await.unwrap_err();
        assert!(
            matches!(error, StorageError::InvalidArgument { .. }),
            "unexpected error: {error}"
        );
        assert_eq!(error.code(), "ProtocolViolation");
        // 说明里不含字段值
        assert!(!error.to_string().contains("relative/path"));
    }
    // 被拒绝后原值不变
    for key in PreferenceKey::ALL {
        assert_eq!(
            history.get_preference(key).await.unwrap(),
            Some(sample(key))
        );
    }

    // 库内写法：`u64` 为十进制字符串
    {
        let connection = raw_open(&dir.path().join("gridyard.db"));
        let json: String = connection
            .query_row(
                "SELECT value_json FROM app_preferences WHERE key = 'resume_quota_bytes'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(json, "\"18446744073709551615\"");
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM app_preferences", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 17);
        // 模拟未来版本写入的未知键
        connection
            .execute(
                "INSERT INTO app_preferences (key, value_json) VALUES ('future_key', '{\"nested\":true}')",
                [],
            )
            .unwrap();
        connection.close().unwrap();
    }

    storage.shutdown();
    drop(storage);

    // 重新打开：12 个键原样读回；未知键被保留且不出现在导出里
    let (storage, _) = open(dir.path());
    let history = storage.history();
    for key in PreferenceKey::ALL {
        assert_eq!(
            history.get_preference(key).await.unwrap(),
            Some(sample(key))
        );
    }
    let exported = history.export_backup().await.unwrap();
    assert_eq!(exported.app_preferences, sample_preferences());
    let json: Value = serde_json::from_slice(&exported.to_json_bytes().unwrap()).unwrap();
    assert_eq!(
        sorted_keys(&json["app_preferences"]),
        EXPORTED_KEYS.iter().map(|key| (*key).to_owned()).collect()
    );
    {
        let connection = raw_open(&dir.path().join("gridyard.db"));
        let unknown: String = connection
            .query_row(
                "SELECT value_json FROM app_preferences WHERE key = 'future_key'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(unknown, "{\"nested\":true}");
        connection.close().unwrap();
    }
    storage.shutdown();
}

/// 建一个「处处有秘密」的存储：秘密只出现在不导出的位置。
async fn seed_dirty(dir: &Path) -> Storage {
    let (storage, _) = open(dir);
    let history = storage.history();
    for key in PreferenceKey::ALL {
        history.set_preference(sample(key)).await.unwrap();
    }
    history
        .upsert_peer_cache(peer_cache(PEER_A, "PIN-123456 vault"))
        .await
        .unwrap();
    for index in 0..3 {
        history.insert_session(session(index)).await.unwrap();
        history.upsert_transfer_item(item(index, 0)).await.unwrap();
        history.upsert_transfer_item(item(index, 1)).await.unwrap();
    }
    for index in 0..4 {
        history.insert_chat_message(chat(index)).await.unwrap();
    }
    let trust = storage.trust();
    for (peer, key) in [(PEER_A, KEY_A1), (PEER_B, KEY_B)] {
        trust
            .set_pin(owned(peer), owned(key), TrustState::Pending)
            .await
            .unwrap();
        trust
            .set_pin(owned(peer), owned(key), TrustState::Trusted)
            .await
            .unwrap();
    }
    // 历史库之外、同处应用数据目录的秘密文件
    fs::write(
        dir.join("secrets.json"),
        br#"{"web_portal_pin":"654321","web_portal_token":"8f7e6d5c4b3a2f1e"}"#,
    )
    .unwrap();
    fs::write(
        dir.join("identity.ed25519.key"),
        b"-----BEGIN PRIVATE KEY-----\nMC4CAQAwBQYDK2VwBCIEISECRETKEYMATERIAL\n-----END PRIVATE KEY-----\n",
    )
    .unwrap();
    fs::create_dir_all(dir.join("staging")).unwrap();
    fs::write(
        dir.join("staging/ab12cd34.part.meta"),
        br#"{"resume_token":"part-secret-777"}"#,
    )
    .unwrap();
    fs::write(dir.join("web-portal.key"), b"tls-secret-key-material").unwrap();
    storage
}

#[tokio::test]
async fn backup_contains_zero_secrets_and_only_the_whitelisted_collections() {
    let dir = TempDir::new("backup-export");
    let storage = seed_dirty(dir.path()).await;
    let history = storage.history();
    assert_eq!(history.list_peer_cache().await.unwrap().len(), 1);

    let exported = history.export_backup().await.unwrap();
    let bytes = exported.to_json_bytes().unwrap();
    let text = String::from_utf8(bytes.clone()).unwrap();

    // ① 文件任何位置都不含秘密
    for secret in SECRET_STRINGS {
        assert!(!text.contains(secret), "the backup leaks {secret:?}");
    }
    // ② 键名层面：顶层闭集、全部键名不含敏感片段
    let json: Value = serde_json::from_slice(&bytes).unwrap();
    let top = sorted_keys(&json);
    assert_eq!(
        top,
        [
            "app_preferences",
            "chat_messages",
            "exported_at_ms",
            "schema_version",
            "transfer_items",
            "transfer_sessions",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect()
    );
    let mut keys = Vec::new();
    collect_keys(&json, &mut keys);
    assert!(!keys.is_empty());
    for key in &keys {
        let lowered = key.to_ascii_lowercase();
        for marker in SENSITIVE_KEY_MARKERS {
            assert!(
                !lowered.contains(marker),
                "sensitive key {key:?} in the backup"
            );
        }
    }
    // ③ 结构与类型
    assert_eq!(json["schema_version"], 1);
    assert!(json["exported_at_ms"].is_string());
    assert!(
        json["exported_at_ms"]
            .as_str()
            .is_some_and(|text| text.parse::<u64>().is_ok())
    );
    assert_eq!(json["transfer_sessions"].as_array().unwrap().len(), 3);
    assert_eq!(json["transfer_items"].as_array().unwrap().len(), 6);
    assert_eq!(json["chat_messages"].as_array().unwrap().len(), 4);
    assert!(json.get("peers_cache").is_none());
    // `u64` 一律十进制字符串
    assert!(json["transfer_sessions"][0]["generation"].is_string());
    assert!(json["transfer_items"][0]["size_bytes"].is_string());
    assert!(json["chat_messages"][0]["utc_ms"].is_string());
    assert_eq!(
        json["app_preferences"]["resume_quota_bytes"],
        json!("18446744073709551615")
    );
    assert_eq!(exported.app_preferences, sample_preferences());
    storage.shutdown();

    // ④ 导入防御：以下文档一律在解析阶段被整体拒收
    let rejected = |value: &Value| {
        let bytes = serde_json::to_vec(value).unwrap();
        let error = BackupDocument::parse(&bytes).expect_err("the document must be rejected");
        (error.clone(), error.code().to_owned())
    };

    let mut bad = json.clone();
    bad["schema_version"] = json!(2);
    assert!(matches!(
        rejected(&bad).0,
        StorageError::BackupRejected {
            reason: "schema_version must be 1"
        }
    ));
    assert_eq!(rejected(&bad).1, "CodecError");

    // 敏感键名：任意层级出现 pin / token / secret / private_key / spki / pins
    for (label, plant) in [
        ("preferences", json!("123456")),
        ("chat row", json!("abcdef")),
        ("session row", json!("x")),
    ] {
        let mut bad = json.clone();
        let target = match label {
            "preferences" => &mut bad["app_preferences"],
            "chat row" => &mut bad["chat_messages"][0],
            _ => &mut bad["transfer_sessions"][0],
        };
        target["pinned_spki"] = plant;
        let (error, code) = rejected(&bad);
        assert!(
            matches!(
                error,
                StorageError::BackupRejected {
                    reason: "a sensitive key name is present"
                }
            ),
            "{label}: {error}"
        );
        assert_eq!(code, "CodecError");
    }
    {
        let mut bad = json.clone();
        bad["trust_pins"] = json!({ "peer": "aa" });
        assert!(matches!(
            rejected(&bad).0,
            StorageError::BackupRejected {
                reason: "a sensitive key name is present"
            }
        ));
    }

    // 非法行：公钥 / 对端标识不是 64 位小写 hex
    for (field, reason) in [
        ("peer_id", "an invalid chat_messages row"),
        ("msg_id", "an invalid chat_messages row"),
    ] {
        let mut bad = json.clone();
        bad["chat_messages"][0][field] = json!("NOT-HEX");
        let (error, code) = rejected(&bad);
        assert!(
            matches!(error, StorageError::BackupRejected { reason: actual } if actual == reason),
            "{error}"
        );
        assert_eq!(code, "CodecError");
    }
    // 孤儿条目：引用的会话不在文档内
    {
        let mut bad = json.clone();
        bad["transfer_items"][0]["session_id"] = json!(format!("{:032x}", 0xff_u32));
        assert!(matches!(
            rejected(&bad).0,
            StorageError::BackupRejected {
                reason: "a transfer_items row whose session is absent"
            }
        ));
    }
    // 文档内重复主键
    {
        let mut bad = json.clone();
        let first = bad["chat_messages"][0].clone();
        bad["chat_messages"].as_array_mut().unwrap().push(first);
        assert!(matches!(
            rejected(&bad).0,
            StorageError::BackupRejected {
                reason: "a duplicate primary key inside the document"
            }
        ));
    }
    // 严格模型：未知字段 / `exported_at_ms` 不是十进制字符串 / 非法偏好值
    {
        let mut bad = json.clone();
        bad["extra"] = json!(1);
        assert!(matches!(rejected(&bad).0, StorageError::Json(_)));
        let mut bad = json.clone();
        bad["exported_at_ms"] = json!(1_700_000_000_000_u64);
        assert!(matches!(rejected(&bad).0, StorageError::Json(_)));
        let mut bad = json.clone();
        bad["app_preferences"]["resume_ttl_hours"] = json!(0);
        assert_eq!(rejected(&bad).1, "CodecError");
    }
    // 大小上限：超过 64 MiB → PayloadTooLarge；恰好上限的字节仍按内容解析
    let huge = vec![b' '; MAX_BACKUP_IMPORT_BYTES + 1];
    assert!(matches!(
        BackupDocument::parse(&huge),
        Err(StorageError::BackupTooLarge)
    ));
    let mut at_limit = vec![b' '; MAX_BACKUP_IMPORT_BYTES];
    at_limit[0] = b'{';
    assert_eq!(
        BackupDocument::parse(&at_limit).unwrap_err().code(),
        "CodecError"
    );

    // ⑤ 合法导入：追加写入；重复导入按主键跳过；只落入白名单集合
    let document = BackupDocument::parse(&bytes).unwrap();
    assert_eq!(document, exported);
    let other_dir = TempDir::new("backup-import");
    let (other, _) = open(other_dir.path());
    let other_history = other.history();
    let report = other_history.import_backup(document.clone()).await.unwrap();
    assert_eq!(
        report,
        gridyard_storage::ImportReport {
            transfer_sessions: AddedSkipped {
                added: 3,
                skipped: 0
            },
            transfer_items: AddedSkipped {
                added: 6,
                skipped: 0
            },
            chat_messages: AddedSkipped {
                added: 4,
                skipped: 0
            },
            app_preferences: AddedSkipped {
                added: 6,
                skipped: 0
            },
            peer_aliases: AddedSkipped::default(),
        }
    );
    let again = other_history.import_backup(document).await.unwrap();
    assert_eq!(
        again,
        gridyard_storage::ImportReport {
            transfer_sessions: AddedSkipped {
                added: 0,
                skipped: 3
            },
            transfer_items: AddedSkipped {
                added: 0,
                skipped: 6
            },
            chat_messages: AddedSkipped {
                added: 0,
                skipped: 4
            },
            app_preferences: AddedSkipped {
                added: 0,
                skipped: 6
            },
            peer_aliases: AddedSkipped::default(),
        }
    );
    let re_exported = other_history.export_backup().await.unwrap();
    assert_eq!(re_exported.transfer_sessions, exported.transfer_sessions);
    assert_eq!(re_exported.transfer_items, exported.transfer_items);
    assert_eq!(re_exported.chat_messages, exported.chat_messages);
    assert_eq!(re_exported.app_preferences, exported.app_preferences);
    // 不导出的键与对端展示缓存没有随备份迁移
    assert_eq!(
        other_history
            .get_preference(PreferenceKey::DeviceName)
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        other_history
            .get_preference(PreferenceKey::ReceiveDir)
            .await
            .unwrap(),
        None
    );
    assert_eq!(other_history.list_peer_cache().await.unwrap().len(), 0);
    assert_eq!(other.trust().inspect().await.unwrap().len(), 0);
    let re_exported_text = String::from_utf8(re_exported.to_json_bytes().unwrap()).unwrap();
    for secret in SECRET_STRINGS {
        assert!(
            !re_exported_text.contains(secret),
            "re-export leaks {secret:?}"
        );
    }
    assert_eq!(
        other_history
            .get_preference(PreferenceKey::ResumeQuotaBytes)
            .await
            .unwrap(),
        Some(PreferenceValue::ResumeQuotaBytes(u64::MAX))
    );

    // ⑥ 写成文件：原子发布、同名避让、不覆盖、可原样解析
    let out = TempDir::new("backup-file");
    let first = write_backup_file(&exported, out.path()).unwrap();
    let wanted = BackupDocument::file_name(exported.exported_at_ms);
    assert_eq!(
        first.file_name().and_then(|name| name.to_str()),
        Some(wanted.as_str())
    );
    assert!(wanted.starts_with("gridyard-backup-") && wanted.ends_with(".json"));
    assert_eq!(fs::read(&first).unwrap(), bytes);
    let second = write_backup_file(&exported, out.path()).unwrap();
    assert_ne!(first, second);
    assert_eq!(
        fs::read(&first).unwrap(),
        bytes,
        "the first file was overwritten"
    );
    assert_eq!(fs::read(&second).unwrap(), bytes);
    // 目录里只有备份文件，没有暂存残留
    assert!(
        list_sorted(out.path())
            .iter()
            .all(|name| name.starts_with("gridyard-backup-"))
    );
    assert_eq!(list_sorted(out.path()).len(), 2);
    assert_eq!(
        BackupDocument::parse(&fs::read(&first).unwrap()).unwrap(),
        exported
    );
    other.shutdown();
}

#[tokio::test]
async fn rejected_imports_never_reach_the_database() {
    let dir = TempDir::new("backup-atomic");
    let (storage, _) = open(dir.path());
    let history = storage.history();
    history.insert_session(session(0)).await.unwrap();
    history.insert_chat_message(chat(0)).await.unwrap();
    let before = history.stats().await.unwrap();

    // 一份「前半合法、后半非法」的文档：不得出现部分写入
    let mut mixed = history.export_backup().await.unwrap();
    mixed.transfer_items.push(item(1, 0));
    let bytes = mixed.to_json_bytes().unwrap();
    let error = BackupDocument::parse(&bytes).unwrap_err();
    assert_eq!(error.code(), "CodecError");
    assert_eq!(history.stats().await.unwrap(), before);
    // 绕过解析直接把非法文档交给 Actor：Actor 再次校验并整体拒绝
    assert_eq!(
        history.import_backup(mixed).await.unwrap_err().code(),
        "CodecError"
    );
    assert_eq!(history.stats().await.unwrap(), before);
    storage.shutdown();
}

#[tokio::test]
async fn backup_peer_aliases_import_never_touches_trust_pins() {
    let dir = TempDir::new("backup-aliases-trust");
    let (storage, _) = open(dir.path());
    storage
        .trust()
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Pending)
        .await
        .unwrap();
    storage
        .trust()
        .set_pin(owned(PEER_A), owned(KEY_A1), TrustState::Trusted)
        .await
        .unwrap();
    let trust_before = fs::read(dir.path().join("trust_pins.json")).unwrap();
    storage
        .history()
        .set_peer_alias(
            owned(PEER_A),
            Some("实验室主机".to_owned()),
            "peer:a".to_owned(),
            1_700_000_000_000,
        )
        .await
        .unwrap();
    let exported = storage.history().export_backup().await.unwrap();
    assert_eq!(
        exported.peer_aliases.get(PEER_A).map(String::as_str),
        Some("实验室主机")
    );
    let parsed = BackupDocument::parse(&exported.to_json_bytes().unwrap()).unwrap();
    storage.shutdown();

    let other_dir = TempDir::new("backup-aliases-dst");
    let (other, _) = open(other_dir.path());
    let trust_empty = fs::read(other_dir.path().join("trust_pins.json")).unwrap();
    let report = other.history().import_backup(parsed).await.unwrap();
    assert_eq!(
        report.peer_aliases,
        AddedSkipped {
            added: 1,
            skipped: 0
        }
    );
    assert_eq!(
        fs::read(other_dir.path().join("trust_pins.json")).unwrap(),
        trust_empty
    );
    assert_eq!(other.trust().inspect().await.unwrap().len(), 0);
    assert_eq!(
        fs::read(dir.path().join("trust_pins.json")).unwrap(),
        trust_before
    );
    let rows = other.history().list_known_peer_cache(10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].alias.as_deref(), Some("实验室主机"));
    other.shutdown();
}
