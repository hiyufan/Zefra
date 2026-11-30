use super::{Failure, Save, Snapshot, internal};
use axum::http::StatusCode;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use std::{
    env, fs, io,
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub(crate) fn path() -> Result<PathBuf, String> {
    if let Some(path) = env::var_os("ZEFRA_DB_PATH") {
        if path.is_empty() {
            return Err("ZEFRA_DB_PATH 需要数据库文件路径".into());
        }
        return std::path::absolute(path).map_err(|e| e.to_string());
    }
    let data = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .ok_or("请设置 ZEFRA_DB_PATH 指定数据库位置")?;
    Ok(data.join("zefra/panel.sqlite3"))
}

#[derive(Clone)]
pub(super) struct Database(Arc<Mutex<Connection>>);

impl Database {
    pub(super) fn open(path: PathBuf) -> Result<Self, String> {
        prepare_file(&path).map_err(|e| format!("无法准备数据库 {}：{e}", path.display()))?;
        let mut conn =
            Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE)
                .map_err(|e| format!("无法打开数据库 {}：{e}", path.display()))?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|e| e.to_string())?;
        let version: i64 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|e| e.to_string())?;
        match version {
            0 => {
                let empty: bool = tx
                    .query_row("SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| {
                        r.get(0)
                    })
                    .map_err(|e| e.to_string())?;
                if !empty {
                    return Err("所选文件已有其他数据库表，请指定 Zefra 数据库".into());
                }
                tx.execute_batch(
                    "CREATE TABLE workspace (
                    id INTEGER PRIMARY KEY CHECK(id = 1),
                    revision INTEGER NOT NULL CHECK(revision > 0),
                    document TEXT NOT NULL
                ); PRAGMA user_version = 1;",
                )
                .map_err(|e| e.to_string())?;
            }
            1 => {
                tx.prepare("SELECT revision, document FROM workspace WHERE id = 1")
                    .map_err(|e| e.to_string())?;
            }
            _ => return Err(format!("不支持工作区数据库版本 {version}")),
        }
        tx.execute_batch(
            "CREATE TABLE IF NOT EXISTS chain_release (
                chain TEXT PRIMARY KEY,
                document TEXT NOT NULL
            )",
        )
        .map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    #[cfg(target_os = "linux")]
    pub(super) fn receipt(&self, name: &str) -> Result<Option<super::publish::Receipt>, Failure> {
        let raw: Option<String> = self
            .0
            .lock()
            .map_err(internal)?
            .query_row(
                "SELECT document FROM chain_release WHERE chain=?1",
                [name],
                |r| r.get(0),
            )
            .optional()
            .map_err(internal)?;
        raw.map(|s| serde_json::from_str(&s).map_err(internal))
            .transpose()
    }
    #[cfg(target_os = "linux")]
    pub(super) fn record(&self, receipt: &super::publish::Receipt) -> Result<(), Failure> {
        let doc = serde_json::to_string(receipt).map_err(internal)?;
        self.0
            .lock()
            .map_err(internal)?
            .execute(
                "INSERT INTO chain_release(chain, document) VALUES (?1, ?2)
             ON CONFLICT(chain) DO UPDATE SET document = excluded.document",
                params![receipt.chain, doc],
            )
            .map_err(internal)?;
        Ok(())
    }
    pub(super) fn read(&self) -> Result<Snapshot, Failure> {
        let row: Option<(i64, String)> = self
            .0
            .lock()
            .map_err(internal)?
            .query_row(
                "SELECT revision, document FROM workspace WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(internal)?;
        match row {
            None => Ok(Snapshot {
                revision: 0,
                workspace: None,
            }),
            Some((revision, text)) => Ok(Snapshot {
                revision,
                workspace: Some(serde_json::from_str(&text).map_err(internal)?),
            }),
        }
    }

    pub(super) fn save(&self, input: Save) -> Result<i64, Failure> {
        let document = serde_json::to_string(&input.workspace).map_err(internal)?;
        let conn = self.0.lock().map_err(internal)?;
        let changed = if input.revision == 0 {
            conn.execute(
                "INSERT INTO workspace(id, revision, document) VALUES (1, 1, ?1)
                          ON CONFLICT(id) DO NOTHING",
                [&document],
            )
        } else {
            conn.execute(
                "UPDATE workspace SET revision = revision + 1, document = ?1
                          WHERE id=1 AND revision=?2",
                params![document, input.revision],
            )
        }
        .map_err(internal)?;
        if changed == 0 {
            return Err((
                StatusCode::CONFLICT,
                "其他页面已保存修改，请刷新后再编辑。".into(),
            ));
        }
        Ok(input.revision + 1)
    }
}

fn prepare_file(path: &std::path::Path) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let mut directory = fs::DirBuilder::new();
        directory.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut directory, 0o700);
        directory.create(parent)?;
    }
    let mut file = fs::OpenOptions::new();
    file.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut file, 0o600);
    file.open(path)?;
    Ok(())
}
