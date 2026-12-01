//! Guarda as conversas em arquivos JSON, uma por conversa.

use crate::model::{repair_history, Conversation};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct ConversationMeta {
    pub id: String,
    pub title: String,
    pub updated_at: i64,
    /// Se a conversa está fixada no topo da lista.
    pub pinned: bool,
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

    /// As fixadas primeiro; dentro de cada grupo, as mais recentes primeiro.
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
                pinned: conv.pinned,
            });
        }
        metas.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at.cmp(&a.updated_at))
        });
        metas
    }

    /// Fixa ou desafixa uma conversa. Devolve se ela existe. Fixar não conta
    /// como atividade: a data da conversa fica como está.
    pub fn set_pinned(&self, id: &str, pinned: bool) -> bool {
        match self.load(id) {
            Some(mut conversation) => {
                conversation.pinned = pinned;
                let _ = self.save(&conversation);
                true
            }
            None => false,
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Block, Role, Turn};

    fn conversation(title: &str, updated_at: i64) -> Conversation {
        let mut conversation = Conversation::new();
        conversation.title = title.to_string();
        conversation.updated_at = updated_at;
        conversation.messages.push(Turn {
            role: Role::User,
            content: vec![Block::Text {
                text: title.to_string(),
            }],
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes: Vec::new(),
        });
        conversation
    }

    fn titles(store: &Store) -> Vec<String> {
        store.list().into_iter().map(|meta| meta.title).collect()
    }

    #[test]
    fn pinned_conversations_come_first_and_stay_pinned() {
        let dir =
            std::env::temp_dir().join(format!("glm-desktop-store-{}", crate::model::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::new(&dir).unwrap();
        let older = conversation("mais antiga", 10);
        let newer = conversation("mais nova", 30);
        let middle = conversation("do meio", 20);
        for conversation in [&older, &newer, &middle] {
            store.save(conversation).unwrap();
        }
        assert_eq!(titles(&store), ["mais nova", "do meio", "mais antiga"]);

        // Fixa a mais antiga: vai para o topo, e a data não muda.
        assert!(store.set_pinned(&older.id, true));
        assert_eq!(titles(&store), ["mais antiga", "mais nova", "do meio"]);
        assert_eq!(store.load(&older.id).unwrap().updated_at, 10);
        assert!(store.list()[0].pinned);
        assert!(!store.list()[1].pinned);

        // É o arquivo que guarda: uma loja nova lê o mesmo.
        let reopened = Store::new(&dir).unwrap();
        assert!(reopened.list()[0].pinned);

        // Desafixa: volta ao lugar por data.
        assert!(reopened.set_pinned(&older.id, false));
        assert_eq!(titles(&reopened), ["mais nova", "do meio", "mais antiga"]);
        assert!(!reopened.set_pinned("nao-existe", true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_older_file_is_not_pinned() {
        let old: Conversation = serde_json::from_str(
            r#"{"id":"a1","title":"x","created_at":1,"updated_at":2,"messages":[]}"#,
        )
        .unwrap();
        assert!(!old.pinned);
    }
}
