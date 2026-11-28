//! Guarda as conversas em arquivos JSON, uma por conversa.

use crate::model::{repair_history, Conversation};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ConversationMeta {
    pub id: String,
    pub title: String,
    pub updated_at: i64,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn new(app_dir: &Path) -> std::io::Result<Store> {
        let dir = app_dir.join("conversations");
        fs::create_dir_all(&dir)?;
        Ok(Store { dir })
    }

    /// Conversas mais recentes primeiro.
    pub fn list(&self) -> Vec<ConversationMeta> {
        let mut metas: Vec<ConversationMeta> = Vec::new();
        let entries = match fs::read_dir(&self.dir) {
            Ok(e) => e,
            Err(_) => return metas,
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let Ok(conv) = serde_json::from_str::<Conversation>(&text) else {
                continue;
            };
            metas.push(ConversationMeta {
                id: conv.id,
                title: conv.title,
                updated_at: conv.updated_at,
            });
        }
        metas.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        metas
    }

    pub fn load(&self, id: &str) -> Option<Conversation> {
        if !safe_id(id) {
            return None;
        }
        let text = fs::read_to_string(self.dir.join(format!("{id}.json"))).ok()?;
        let mut conv: Conversation = serde_json::from_str(&text).ok()?;
        repair_history(&mut conv.messages);
        Some(conv)
    }

    pub fn save(&self, conv: &Conversation) -> std::io::Result<()> {
        if !safe_id(&conv.id) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "id de conversa inválido",
            ));
        }
        let text = serde_json::to_string_pretty(conv)?;
        fs::write(self.dir.join(format!("{}.json", conv.id)), text)
    }

    pub fn delete(&self, id: &str) -> std::io::Result<()> {
        if !safe_id(id) {
            return Ok(());
        }
        let path = self.dir.join(format!("{id}.json"));
        if path.exists() {
            fs::remove_file(path)?;
        }
        Ok(())
    }
}

/// Só aceita ids hexadecimais, para nunca montar um caminho fora da pasta.
fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_hexdigit())
}
