//! Skills: pastas com um arquivo SKILL.md (cabeçalho com nome e descrição, e
//! instruções em Markdown), no mesmo formato usado pelo Claude. Só o nome e a
//! descrição entram no prompt; o corpo é carregado quando preciso, pela
//! ferramenta `load_skill`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct Skill {
    pub name: String,
    pub description: String,
    pub body: String,
    pub dir: PathBuf,
}

/// Skills embutidas, gravadas na pasta do usuário no primeiro uso para que
/// possam ser editadas ou removidas como qualquer outra.
pub const BUILTIN: &[(&str, &str)] = &[
    (
        "analise-vaga-curriculo",
        include_str!("../skills/analise-vaga-curriculo/SKILL.md"),
    ),
    (
        "relatorio-html",
        include_str!("../skills/relatorio-html/SKILL.md"),
    ),
];

pub fn dir(app_dir: &Path) -> PathBuf {
    app_dir.join("skills")
}

/// Separa o cabeçalho (`---` ... `---`) do corpo. Devolve (nome, descrição, corpo).
pub fn parse(text: &str) -> Option<(String, String, String)> {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut name = String::new();
    let mut description = String::new();
    let mut body: Vec<&str> = Vec::new();
    let mut in_header = true;
    let mut closed = false;
    for line in lines {
        if in_header {
            let trimmed = line.trim();
            if trimmed == "---" || trimmed == "..." {
                in_header = false;
                closed = true;
                continue;
            }
            if let Some(value) = trimmed.strip_prefix("name:") {
                name = clean(value);
            } else if let Some(value) = trimmed.strip_prefix("description:") {
                description = clean(value);
            }
        } else {
            body.push(line);
        }
    }
    if !closed || name.is_empty() {
        return None;
    }
    Some((name, description, body.join("\n").trim().to_string()))
}

fn clean(value: &str) -> String {
    let value = value.trim();
    value
        .strip_prefix('"')
        .and_then(|v| v.strip_suffix('"'))
        .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
        .unwrap_or(value)
        .trim()
        .to_string()
}

pub fn ensure_builtin(app_dir: &Path) -> io::Result<()> {
    let root = dir(app_dir);
    for (name, content) in BUILTIN {
        let path = root.join(name).join("SKILL.md");
        if !path.exists() {
            fs::create_dir_all(root.join(name))?;
            fs::write(path, content)?;
        }
    }
    Ok(())
}

/// Carrega toda pasta de skill válida, em ordem alfabética de nome.
pub fn load_all(app_dir: &Path) -> Vec<Skill> {
    let root = dir(app_dir);
    let mut skills: Vec<Skill> = Vec::new();
    let Ok(entries) = fs::read_dir(&root) else {
        return skills;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let file = path.join("SKILL.md");
        let Ok(text) = fs::read_to_string(&file) else {
            continue;
        };
        if let Some((name, description, body)) = parse(&text) {
            skills.push(Skill {
                name,
                description,
                body,
                dir: path,
            });
        }
    }
    skills.sort_by(|a, b| a.name.cmp(&b.name));
    skills
}

/// Trecho do prompt do sistema que lista as skills disponíveis.
pub fn index_prompt(skills: &[Skill]) -> String {
    if skills.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "## Skills\n\nSkills são instruções especializadas que você carrega quando a tarefa combina com uma delas. Disponíveis (nome: quando usar):\n\n",
    );
    for skill in skills {
        out.push_str(&format!("- {}: {}\n", skill.name, skill.description));
    }
    out.push_str("\nAntes de começar uma tarefa que combine com uma skill, chame a ferramenta `load_skill` com o nome dela e siga o corpo da skill, inclusive rodando scripts da pasta da skill quando ela pedir.\n");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter() {
        let text = "---\nname: demo\ndescription: \"Faz X\"\n---\n# Corpo\n\nTexto.\n";
        let (name, description, body) = parse(text).unwrap();
        assert_eq!(name, "demo");
        assert_eq!(description, "Faz X");
        assert_eq!(body, "# Corpo\n\nTexto.");
    }

    #[test]
    fn rejects_file_without_frontmatter() {
        assert!(parse("# Só um título\n").is_none());
    }
}
