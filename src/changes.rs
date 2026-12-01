//! Registro das alterações que o assistente faz nos arquivos, para o usuário
//! ver o que mudou e poder desfazer.
//!
//! Antes de cada gravação (`write_file`, `edit_file`) as duas versões do
//! arquivo, a de antes e a de depois, são guardadas na pasta de alterações da
//! conversa (`%APPDATA%\glm-desktop\changes\<conversa>\`). O registro fica na
//! conversa, ao lado do resultado da chamada (ver `model::FileChange`). Só se
//! desfaz uma alteração se o arquivo ainda estiver como o assistente o deixou,
//! para não apagar o que veio depois. Comandos rodados com `run_command` não
//! passam por aqui: o que eles mudarem fica sem cópia.

use crate::model::{Conversation, FileChange};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

/// Até quanto guardar de cópias, em bytes. Passando disso, as mais antigas
/// saem quando o programa abre.
const MAX_TOTAL: u64 = 512 * 1024 * 1024;

/// Acima de tantas células na comparação, achar a menor diferença custaria
/// demais. Aí o trecho do meio aparece inteiro como trocado.
const MAX_CELLS: usize = 4_000_000;

/// Quantas linhas iguais aparecem em volta de cada mudança.
const CONTEXT: usize = 3;

/// Por que não deu para desfazer sem apagar o que veio depois.
pub const CHANGED_AFTER: &str = "O arquivo mudou depois desta alteração: foi você, um comando ou \
                            outra edição do assistente. Não desfiz, para não apagar o que veio \
                            depois.";

/// O que deu tentar desfazer uma alteração numa conversa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Undone {
    /// Deu certo. O texto é para o aviso da tela.
    Done(String),
    /// Não mexeu: o arquivo mudou depois da alteração. A linha passa a
    /// oferecer só restaurar a versão anterior.
    ChangedAfter,
    /// Não deu, por outro motivo.
    Failed(String),
}

/// Desfaz, na conversa aberta, a alteração de id dado: devolve o arquivo ao
/// que era e marca o registro como desfeito. `root` é a pasta de cópias do
/// aplicativo, que tem uma subpasta por conversa.
pub fn undo_in(conversation: &mut Conversation, root: &Path, id: &str, force: bool) -> Undone {
    let Some(change) = conversation
        .messages
        .iter()
        .flat_map(|turn| turn.file_changes.iter())
        .find(|change| change.id == id)
        .cloned()
    else {
        return Undone::Failed("Esta alteração não está mais nesta conversa.".to_string());
    };
    if change.undone {
        return Undone::Failed("Esta alteração já foi desfeita.".to_string());
    }
    let Some(folder) = dir_for(root, &conversation.id) else {
        return Undone::Failed("O id desta conversa não é válido.".to_string());
    };
    // Antes de mexer, confere se o arquivo ainda está como o assistente o
    // deixou: se mudou, desfazer apagaria o que veio depois.
    let intact = is_intact(&folder, &change);
    // `over`: a versão anterior foi gravada por cima de alterações posteriores.
    let (result, over) = match (&intact, force) {
        (Ok(false), false) => return Undone::ChangedAfter,
        (Ok(false), true) => (restore(&folder, &change), true),
        (Ok(true), _) => (undo(&folder, &change), false),
        (Err(error), _) => (Err(error.clone()), false),
    };
    match result {
        Err(message) => Undone::Failed(message),
        Ok(()) => {
            for saved in conversation
                .messages
                .iter_mut()
                .flat_map(|turn| turn.file_changes.iter_mut())
                .filter(|saved| saved.id == id)
            {
                saved.undone = true;
            }
            Undone::Done(undone_message(&change, over))
        }
    }
}

/// O aviso da tela depois de desfazer.
fn undone_message(change: &FileChange, restored_over: bool) -> String {
    let name = std::path::Path::new(&change.path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| change.path.clone());
    if restored_over {
        format!("Versão anterior de `{name}` gravada de volta.")
    } else if change.created {
        format!(
            "Alteração em `{name}` desfeita. O arquivo foi apagado, porque não \
             existia antes."
        )
    } else {
        format!("Alteração em `{name}` desfeita.")
    }
}

/// Avisos de desfazer que o modelo ainda não recebeu. Eles vão junto com a
/// próxima mensagem do usuário, sem aparecer na conversa; por isso cada
/// registro marca quando já foi contado.
pub fn notices(conversation: &mut Conversation) -> Vec<String> {
    let mut notes = Vec::new();
    for change in conversation
        .messages
        .iter_mut()
        .flat_map(|turn| turn.file_changes.iter_mut())
        .filter(|change| change.undone && !change.told)
    {
        change.told = true;
        notes.push(notice(change));
    }
    notes
}

/// Como um aviso do programa começa e termina dentro da mensagem do usuário.
/// Ele vai para o modelo e não aparece na conversa.
pub const NOTICE: &str = "<aviso_do_programa>";
const NOTICE_END: &str = "</aviso_do_programa>";

/// O aviso de que o usuário desfez uma alteração. Sem ele, o modelo seguiria
/// achando que o arquivo está como ele gravou.
pub fn notice(change: &FileChange) -> String {
    let what = if change.created {
        format!("o arquivo `{}`, que você criou", change.path)
    } else {
        format!("a alteração que você fez em `{}`", change.path)
    };
    let state = if change.created {
        "Ele não existe mais."
    } else {
        "O arquivo voltou a ser o que era antes dessa alteração."
    };
    format!("{NOTICE}O usuário desfez, no aplicativo, {what}. {state} Leia o arquivo antes de mexer nele de novo.{NOTICE_END}")
}

/// A pasta de cópias de uma conversa. `None` para um id que não é de conversa,
/// para nunca montar um caminho fora da pasta de dados.
pub fn dir_for(root: &Path, conversation: &str) -> Option<PathBuf> {
    let safe = !conversation.is_empty() && conversation.chars().all(|c| c.is_ascii_hexdigit());
    safe.then(|| root.join(conversation))
}

/// Guarda as duas versões do arquivo, antes de ele ser gravado. `bytes` é o
/// que será gravado e `created_dirs` as pastas que a gravação acabou de criar.
/// Sem pasta de cópias (`folder` vazio), não há registro.
///
/// O `tool_use_id` do registro fica vazio: quem chamou é quem preenche.
pub fn record(
    folder: Option<&Path>,
    path: &Path,
    bytes: &[u8],
    created_dirs: Vec<PathBuf>,
) -> io::Result<Option<FileChange>> {
    let Some(folder) = folder else {
        return Ok(None);
    };
    let id = crate::model::new_id();
    let existed = path.exists();
    std::fs::create_dir_all(folder)?;
    if existed {
        std::fs::write(folder.join(format!("{id}.before")), std::fs::read(path)?)?;
    }
    std::fs::write(folder.join(format!("{id}.after")), bytes)?;
    Ok(Some(FileChange {
        id,
        tool_use_id: String::new(),
        path: crate::tools::display(path),
        created: !existed,
        created_dirs: created_dirs
            .iter()
            .map(|dir| crate::tools::display(dir))
            .collect(),
        undone: false,
        told: false,
    }))
}

/// Tira as cópias de uma gravação que não chegou a acontecer.
pub fn discard(folder: Option<&Path>, change: &FileChange) {
    if let Some(folder) = folder {
        let _ = std::fs::remove_file(folder.join(format!("{}.before", change.id)));
        let _ = std::fs::remove_file(folder.join(format!("{}.after", change.id)));
    }
}

/// Devolve o arquivo ao que era antes da alteração. Só funciona se ele ainda
/// estiver como o assistente o deixou; senão, devolve o motivo.
pub fn undo(folder: &Path, change: &FileChange) -> Result<(), String> {
    if !is_intact(folder, change)? {
        return Err(CHANGED_AFTER.to_string());
    }
    put_back(folder, change)
}

/// Grava de novo a versão anterior, mesmo que o arquivo tenha mudado depois.
/// É para quando o usuário já viu o motivo de [`undo`] e quer mesmo assim.
pub fn restore(folder: &Path, change: &FileChange) -> Result<(), String> {
    if change.created {
        // Arquivo criado não tem versão anterior: só há o caminho normal.
        return undo(folder, change);
    }
    put_back(folder, change)
}

/// Se o arquivo ainda está igual ao que o assistente gravou. Arquivo que
/// desapareceu depois conta como intacto: devolver a versão anterior não
/// apaga nada. A interface pergunta isto antes de tentar [`undo`], para
// explicar o caso do arquivo que mudou depois.
pub fn is_intact(folder: &Path, change: &FileChange) -> Result<bool, String> {
    let after = copy(folder, change, "after")?;
    match std::fs::read(&change.path) {
        Ok(current) => Ok(current == after),
        Err(_) if !Path::new(&change.path).exists() => Ok(true),
        Err(error) => Err(format!(
            "Não consegui ler `{}` para conferir: {error}",
            change.path
        )),
    }
}

fn put_back(folder: &Path, change: &FileChange) -> Result<(), String> {
    let path = Path::new(&change.path);
    let failed = |error: io::Error| {
        format!(
            "Não consegui devolver `{}` ao que era: {error}",
            change.path
        )
    };
    if change.created {
        // O arquivo não existia: desfazer é apagar. As pastas que a gravação
        // criou saem também, desde que tenham ficado vazias.
        if path.exists() {
            std::fs::remove_file(path).map_err(failed)?;
        }
        for dir in &change.created_dirs {
            let _ = std::fs::remove_dir(dir);
        }
        return Ok(());
    }
    let before = copy(folder, change, "before")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(failed)?;
    }
    std::fs::write(path, before).map_err(failed)
}

fn copy(folder: &Path, change: &FileChange, which: &str) -> Result<Vec<u8>, String> {
    std::fs::read(folder.join(format!("{}.{which}", change.id))).map_err(|_| {
        format!(
            "A cópia de segurança desta alteração não existe mais no computador (`{}`).",
            change.path
        )
    })
}

/// Uma linha do lado a lado entre a versão de antes e a de depois.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// Igual nos dois.
    Same(String),
    /// Só na versão de antes.
    Removed(String),
    /// Só na versão de depois.
    Added(String),
    /// Tantas linhas iguais foram deixadas de fora aqui.
    Gap(usize),
}

/// A diferença entre dois textos, já com as linhas de contexto escolhidas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub lines: Vec<Line>,
    /// Quantas linhas entraram e saíram, contando as que ficaram de fora.
    pub added: usize,
    pub removed: usize,
}

/// Os três passos da comparação: linha igual nos dois, linha que saiu e linha
/// que entrou.
const SAME: u8 = 0;
const REMOVED: u8 = 1;
const ADDED: u8 = 2;

/// As linhas que mudaram de um texto para o outro, com três linhas iguais em
/// volta de cada mudança. O fim de linha não conta: arquivo que só trocou
/// CRLF por LF não tem diferença.
pub fn diff(before: &str, after: &str) -> Diff {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let ops = compare(&old, &new);

    // Ficam as linhas iguais que estão a até `CONTEXT` mudanças de distância.
    let mut shown = vec![false; ops.len()];
    let mut distance = usize::MAX;
    for (k, &op) in ops.iter().enumerate() {
        distance = if op == SAME {
            distance.saturating_add(1)
        } else {
            0
        };
        shown[k] = op != SAME || distance <= CONTEXT;
    }
    distance = usize::MAX;
    for k in (0..ops.len()).rev() {
        distance = if ops[k] == SAME {
            distance.saturating_add(1)
        } else {
            0
        };
        shown[k] |= ops[k] != SAME || distance <= CONTEXT;
    }

    let mut diff = Diff {
        lines: Vec::new(),
        added: 0,
        removed: 0,
    };
    let (mut i, mut j) = (0, 0);
    let mut skipped = 0;
    for (k, &op) in ops.iter().enumerate() {
        if !shown[k] {
            // Só linha igual fica de fora: anda nos dois textos.
            skipped += 1;
            i += 1;
            j += 1;
            continue;
        }
        if skipped > 0 {
            diff.lines.push(Line::Gap(skipped));
            skipped = 0;
        }
        match op {
            REMOVED => {
                diff.lines.push(Line::Removed(old[i].to_string()));
                i += 1;
                diff.removed += 1;
            }
            ADDED => {
                diff.lines.push(Line::Added(new[j].to_string()));
                j += 1;
                diff.added += 1;
            }
            _ => {
                diff.lines.push(Line::Same(old[i].to_string()));
                i += 1;
                j += 1;
            }
        }
    }
    if skipped > 0 {
        diff.lines.push(Line::Gap(skipped));
    }
    diff
}

/// A sequência de passos que leva de `old` a `new`. O começo e o fim iguais
/// saem de cima antes, porque é onde as edições costumam não mexer.
fn compare(old: &[&str], new: &[&str]) -> Vec<u8> {
    let mut start = 0;
    while start < old.len() && start < new.len() && old[start] == new[start] {
        start += 1;
    }
    let mut end = 0;
    while end < old.len() - start
        && end < new.len() - start
        && old[old.len() - 1 - end] == new[new.len() - 1 - end]
    {
        end += 1;
    }
    let (mid_old, mid_new) = (&old[start..old.len() - end], &new[start..new.len() - end]);
    let mut ops = vec![SAME; start];
    if mid_old.len() * mid_new.len() > MAX_CELLS {
        // Trecho grande demais para comparar linha a linha: mostra como trocado.
        ops.extend(std::iter::repeat_n(REMOVED, mid_old.len()));
        ops.extend(std::iter::repeat_n(ADDED, mid_new.len()));
    } else {
        ops.extend(smallest(mid_old, mid_new));
    }
    ops.extend(std::iter::repeat_n(SAME, end));
    ops
}

/// A menor sequência de saídas e entradas que leva de `a` a `b`, achada pela
/// maior subsequência comum. Entre duas respostas do mesmo tamanho, saída vem
/// antes de entrada.
fn smallest(a: &[&str], b: &[&str]) -> Vec<u8> {
    let (n, m) = (a.len(), b.len());
    let stride = m + 1;
    // Como cada casa foi alcançada: 1 da diagonal, 2 de cima, 3 do lado.
    let mut from = vec![0u8; (n + 1) * stride];
    let mut above = vec![0u32; stride];
    let mut row = vec![0u32; stride];
    for i in 1..=n {
        row[0] = 0;
        for j in 1..=m {
            if a[i - 1] == b[j - 1] {
                row[j] = above[j - 1] + 1;
                from[i * stride + j] = 1;
            } else if row[j - 1] >= above[j] {
                // Empate: fica vindo do lado. O caminho de volta começa no fim,
                // então a saída acaba na frente da entrada, como se espera de
                // um comparador.
                row[j] = row[j - 1];
                from[i * stride + j] = 3;
            } else {
                row[j] = above[j];
                from[i * stride + j] = 2;
            }
        }
        std::mem::swap(&mut above, &mut row);
    }
    let mut ops = Vec::with_capacity(n + m);
    let (mut i, mut j) = (n, m);
    while i > 0 && j > 0 {
        match from[i * stride + j] {
            1 => {
                i -= 1;
                j -= 1;
                ops.push(SAME);
            }
            2 => {
                i -= 1;
                ops.push(REMOVED);
            }
            _ => {
                j -= 1;
                ops.push(ADDED);
            }
        }
    }
    ops.extend(std::iter::repeat_n(REMOVED, i));
    ops.extend(std::iter::repeat_n(ADDED, j));
    ops.reverse();
    ops
}

/// O que mostrar para uma alteração.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shown {
    Diff(Diff),
    /// Uma das versões não é texto.
    Binary,
    /// As cópias não existem mais no computador.
    Missing,
}

/// A diferença de cada alteração, calculada uma vez só: o comparador pode
/// custar para arquivo grande, e a conversa é redesenhada a todo momento.
#[derive(Debug, Default)]
pub struct DiffCache {
    folder: Option<PathBuf>,
    memo: HashMap<String, Arc<Shown>>,
}

impl DiffCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Passa a usar as cópias de outra conversa. Esquece o que já calculou.
    pub fn watch(&mut self, folder: Option<PathBuf>) {
        if self.folder != folder {
            self.folder = folder;
            self.memo.clear();
        }
    }

    pub fn show(&mut self, change: &FileChange) -> Arc<Shown> {
        if let Some(shown) = self.memo.get(&change.id) {
            return Arc::clone(shown);
        }
        let shown = Arc::new(match &self.folder {
            None => Shown::Missing,
            Some(folder) => load(folder, change),
        });
        self.memo.insert(change.id.clone(), Arc::clone(&shown));
        shown
    }
}

fn load(folder: &Path, change: &FileChange) -> Shown {
    let copy = |which: &str| std::fs::read(folder.join(format!("{}.{which}", change.id)));
    let before = if change.created {
        // Arquivo criado não tinha versão de antes.
        Ok(String::new())
    } else {
        read_text(copy("before"))
    };
    let after = read_text(copy("after"));
    match (before, after) {
        (Ok(before), Ok(after)) => Shown::Diff(diff(&before, &after)),
        (Err(Why::Gone), _) | (_, Err(Why::Gone)) => Shown::Missing,
        _ => Shown::Binary,
    }
}

/// Por que uma cópia não virou texto.
enum Why {
    /// O arquivo da cópia não está lá.
    Gone,
    /// Não está em UTF-8.
    Binary,
}

fn read_text(bytes: io::Result<Vec<u8>>) -> Result<String, Why> {
    match bytes {
        Err(_) => Err(Why::Gone),
        Ok(bytes) => String::from_utf8(bytes).map_err(|_| Why::Binary),
    }
}

/// O que saiu na limpeza da pasta de cópias.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Cleaned {
    /// Pastas de conversas que não existem mais, e arquivos soltos.
    pub folders: usize,
    /// Cópias antigas, tiradas por passarem do tamanho máximo.
    pub files: usize,
}

/// Limpa a pasta de cópias quando o programa abre. Saem as pastas de conversas
/// que já não existem e, se as cópias passarem do limite, as mais antigas, até
/// ficarem na metade dele.
pub fn tidy(root: &Path, conversations: &[String]) -> io::Result<Cleaned> {
    tidy_with_limit(root, conversations, MAX_TOTAL)
}

fn tidy_with_limit(root: &Path, conversations: &[String], max_total: u64) -> io::Result<Cleaned> {
    // Esta função apaga pastas inteiras: só dentro da pasta de cópias.
    if root.file_name().and_then(|name| name.to_str()) != Some("changes") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "só limpo a pasta `changes`",
        ));
    }
    let mut cleaned = Cleaned::default();
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(cleaned),
        Err(error) => return Err(error),
    };
    let mut kept: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|name| name.to_str());
        let is_conversation = name.is_some_and(|name| conversations.iter().any(|id| id == name));
        if is_conversation && path.is_dir() {
            collect(&path, &mut kept)?;
            continue;
        }
        let gone = if path.is_dir() {
            std::fs::remove_dir_all(&path).is_ok()
        } else {
            std::fs::remove_file(&path).is_ok()
        };
        cleaned.folders += usize::from(gone);
    }
    let total: u64 = kept.iter().map(|(_, size, _)| *size).sum();
    if total > max_total {
        kept.sort_by_key(|(_, _, modified)| *modified);
        let mut left = total;
        for (path, size, _) in kept {
            if left <= max_total / 2 {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                left -= size;
                cleaned.files += 1;
            }
        }
    }
    Ok(cleaned)
}

/// Todos os arquivos de dentro, com tamanho e data de alteração.
fn collect(folder: &Path, out: &mut Vec<(PathBuf, u64, SystemTime)>) -> io::Result<()> {
    for entry in std::fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        let meta = entry.metadata()?;
        if meta.is_dir() {
            collect(&path, out)?;
        } else {
            out.push((
                path,
                meta.len(),
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Turn;
    use std::time::Duration;

    /// Uma pasta de cópias e um arquivo de trabalho, dentro de uma pasta
    /// temporária. Devolve (raiz, pasta de cópias, arquivo).
    fn setup() -> (PathBuf, PathBuf, PathBuf) {
        let root =
            std::env::temp_dir().join(format!("glm-desktop-alteracoes-{}", crate::model::new_id()));
        let folder = root.join("c1");
        let file = root.join("nota.txt");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&file, "linha 1\r\nlinha 2\r\nlinha 3\r\n").unwrap();
        (root, folder, file)
    }

    /// Grava o arquivo passando pelo registro, como a ferramenta faz.
    fn recorded(folder: &Path, file: &Path, new: &[u8]) -> FileChange {
        let change = record(Some(folder), file, new, Vec::new())
            .unwrap()
            .expect("com pasta, há registro");
        std::fs::write(file, new).unwrap();
        change
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn an_edited_file_goes_back_to_what_it_was() {
        let (root, folder, file) = setup();
        let change = recorded(&folder, &file, b"linha 1\r\nLINHA 2\r\nlinha 3\r\n");
        assert!(!change.created);
        assert!(change.tool_use_id.is_empty(), "quem chamou é quem preenche");
        assert!(change.path.ends_with("nota.txt"), "{}", change.path);
        // As duas versões ficaram guardadas.
        assert_eq!(
            names(&folder),
            [
                format!("{}.after", change.id),
                format!("{}.before", change.id)
            ]
        );

        undo(&folder, &change).unwrap();
        // Igual ao original, com o fim de linha de antes.
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"linha 1\r\nlinha 2\r\nlinha 3\r\n"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn undo_refuses_when_the_file_changed_afterwards() {
        let (root, folder, file) = setup();
        let change = recorded(&folder, &file, b"linha 1\r\nLINHA 2\r\nlinha 3\r\n");
        // O usuário (ou um comando) mexeu no arquivo depois do assistente.
        std::fs::write(&file, "linha 1\r\nMINHA EDICAO\r\nlinha 3\r\n").unwrap();

        let error = undo(&folder, &change).unwrap_err();
        assert!(error.contains("mudou depois desta alteração"), "{error}");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "linha 1\r\nMINHA EDICAO\r\nlinha 3\r\n",
            "nada foi tocado"
        );

        // Sabendo disso, o usuário pode querer a versão anterior mesmo assim.
        restore(&folder, &change).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "linha 1\r\nlinha 2\r\nlinha 3\r\n"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn undo_walks_backwards_through_edits_in_sequence() {
        let (root, folder, file) = setup();
        // Duas edições em sequência: só se desfaz a última primeiro.
        let first = recorded(&folder, &file, b"primeira\r\n");
        let second = recorded(&folder, &file, b"segunda\r\n");
        assert!(
            undo(&folder, &first).is_err(),
            "a segunda edição ainda está lá"
        );
        undo(&folder, &second).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "primeira\r\n");
        undo(&folder, &first).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "linha 1\r\nlinha 2\r\nlinha 3\r\n"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_created_file_is_removed_with_the_folders_the_write_created() {
        let (root, folder, _) = setup();
        let file = root.join("novo/pasta/arquivo.txt");
        let created_dirs = vec![root.join("novo/pasta"), root.join("novo")];
        let change = record(Some(&folder), &file, b"texto\n", created_dirs)
            .unwrap()
            .unwrap();
        assert!(change.created);
        assert_eq!(change.created_dirs.len(), 2, "{:?}", change.created_dirs);
        assert_eq!(
            names(&folder),
            [format!("{}.after", change.id)],
            "arquivo criado não tem versão de antes"
        );
        std::fs::create_dir_all(root.join("novo/pasta")).unwrap();
        std::fs::write(&file, b"texto\n").unwrap();
        // Outro arquivo na pasta de cima: ela tem de ficar.
        std::fs::write(root.join("novo/outro.txt"), b"x").unwrap();

        undo(&folder, &change).unwrap();
        assert!(!file.exists());
        assert!(
            !root.join("novo/pasta").exists(),
            "a pasta que a gravação criou sai se ficar vazia"
        );
        assert!(root.join("novo").exists(), "pasta com outro conteúdo fica");

        // Criado e depois alterado por alguém: não apaga, nem restaurando.
        let file = root.join("novo2/arquivo.txt");
        let change = record(Some(&folder), &file, b"texto\n", vec![root.join("novo2")])
            .unwrap()
            .unwrap();
        std::fs::create_dir_all(root.join("novo2")).unwrap();
        std::fs::write(&file, b"texto\nmais").unwrap();
        assert!(undo(&folder, &change).is_err());
        assert!(restore(&folder, &change).is_err());
        assert!(file.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn missing_copies_are_reported_without_touching_the_file() {
        let (root, folder, file) = setup();
        let change = recorded(&folder, &file, b"novo\r\n");
        std::fs::remove_file(folder.join(format!("{}.before", change.id))).unwrap();
        let error = undo(&folder, &change).unwrap_err();
        assert!(error.contains("cópia de segurança"), "{error}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "novo\r\n");

        // Arquivo que desapareceu depois: devolver a versão anterior não
        // apaga nada.
        std::fs::write(
            folder.join(format!("{}.before", change.id)),
            "linha 1\r\nlinha 2\r\nlinha 3\r\n",
        )
        .unwrap();
        std::fs::remove_file(&file).unwrap();
        undo(&folder, &change).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "linha 1\r\nlinha 2\r\nlinha 3\r\n"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn without_a_folder_nothing_is_recorded() {
        let (root, _, file) = setup();
        assert_eq!(record(None, &file, b"x", Vec::new()).unwrap(), None);
        // Sem registro, não há o que desfazer nem o que mostrar.
        let change = FileChange {
            id: "x".to_string(),
            tool_use_id: "t".to_string(),
            path: file.to_string_lossy().into_owned(),
            created: false,
            created_dirs: Vec::new(),
            undone: false,
            told: false,
        };
        discard(None, &change);
        assert_eq!(DiffCache::new().show(&change).as_ref(), &Shown::Missing);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn only_real_conversation_ids_get_a_folder() {
        let root = Path::new("raiz");
        assert_eq!(
            dir_for(root, "1a232b3acdd1"),
            Some(root.join("1a232b3acdd1"))
        );
        for bad in ["", "..", "conversations", "c1/../../outra", "Config.json"] {
            assert_eq!(dir_for(root, bad), None, "{bad}");
        }
    }

    #[test]
    fn undoing_inside_a_conversation_marks_the_change_and_explains() {
        use crate::model::{Block, Conversation, Role};
        let (root, _, file) = setup();
        // As cópias ficam na pasta da conversa, dentro da pasta de cópias.
        let copies = root.join("changes");
        let mut conversation = Conversation::new();
        let folder = copies.join(&conversation.id);
        let turn = |change: FileChange| Turn {
            role: Role::User,
            content: vec![Block::ToolResult {
                tool_use_id: change.tool_use_id.clone(),
                content: "ok".to_string(),
                is_error: false,
            }],
            attachments: Vec::new(),
            usage: None,
            thinking_ms: None,
            helper_traces: Vec::new(),
            file_changes: vec![change],
        };
        let edit = |path: &Path, bytes: &[u8], id: &str| {
            let mut change = record(Some(&folder), path, bytes, Vec::new())
                .unwrap()
                .unwrap();
            change.tool_use_id = id.to_string();
            std::fs::write(path, bytes).unwrap();
            change
        };
        let edited = edit(&file, b"linha 1\r\nLINHA 2\r\nlinha 3\r\n", "t1");
        conversation.messages.push(turn(edited.clone()));
        let created = edit(&root.join("novo.txt"), b"novo\n", "t2");
        conversation.messages.push(turn(created.clone()));

        // Desfazer a edição: o arquivo volta e o registro fica marcado.
        assert_eq!(
            undo_in(&mut conversation, &copies, &edited.id, false),
            Undone::Done("Alteração em `nota.txt` desfeita.".to_string())
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "linha 1\r\nlinha 2\r\nlinha 3\r\n"
        );
        assert!(conversation.messages[0].file_changes[0].undone);
        assert!(matches!(
            undo_in(&mut conversation, &copies, &edited.id, false),
            Undone::Failed(_)
        ));
        // Desfazer a criação: o arquivo some.
        assert_eq!(
            undo_in(&mut conversation, &copies, &created.id, false),
            Undone::Done(
                "Alteração em `novo.txt` desfeita. O arquivo foi apagado, porque não \
                 existia antes."
                    .to_string()
            )
        );
        assert!(!root.join("novo.txt").exists());

        // Arquivo que mudou depois: não mexe e diz por quê.
        let third = edit(&file, b"terceira\r\n", "t3");
        conversation.messages.push(turn(third.clone()));
        std::fs::write(&file, "do usuario\r\n").unwrap();
        assert_eq!(
            undo_in(&mut conversation, &copies, &third.id, false),
            Undone::ChangedAfter
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "do usuario\r\n");
        assert!(!conversation.messages[2].file_changes[0].undone);
        // Sabendo disso, o usuário manda restaurar mesmo assim.
        assert_eq!(
            undo_in(&mut conversation, &copies, &third.id, true),
            Undone::Done("Versão anterior de `nota.txt` gravada de volta.".to_string())
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "linha 1\r\nlinha 2\r\nlinha 3\r\n"
        );
        // Alteração que não é desta conversa.
        assert!(matches!(
            undo_in(&mut conversation, &copies, "nao-existe", false),
            Undone::Failed(_)
        ));

        // O modelo fica sabendo de cada desfazer uma vez, na próxima mensagem.
        let notes = notices(&mut conversation);
        assert_eq!(notes.len(), 3, "{notes:?}");
        for note in &notes {
            assert!(
                note.starts_with(NOTICE) && note.ends_with(NOTICE_END),
                "{note}"
            );
            assert!(note.contains("O usuário desfez, no aplicativo"), "{note}");
        }
        assert!(notes[0].contains(&format!("alteração que você fez em `{}`", edited.path)));
        assert!(
            notes[1].contains(&format!("o arquivo `{}`, que você criou", created.path))
                && notes[1].contains("Ele não existe mais.")
        );
        assert!(notes[2].contains("Leia o arquivo antes de mexer nele de novo."));
        assert!(notices(&mut conversation).is_empty(), "não repete");

        // E o registro não vai para o modelo: só o aviso, dentro da mensagem.
        let sent = conversation.messages[0].to_api().to_string();
        assert!(!sent.contains("file_changes") && !sent.contains(&edited.id));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_difference_shows_what_came_in_and_what_went_out() {
        // Arquivo novo: tudo entrou.
        assert_eq!(
            diff("", "a\nb\n"),
            Diff {
                lines: vec![Line::Added("a".into()), Line::Added("b".into())],
                added: 2,
                removed: 0,
            }
        );
        // Igual: nada a mostrar.
        assert_eq!(
            diff("a\nb\n", "a\nb\n"),
            Diff {
                lines: vec![Line::Gap(2)],
                added: 0,
                removed: 0,
            }
        );
        // Só o fim de linha mudou: para o usuário, é o mesmo arquivo.
        assert_eq!(diff("a\r\nb\r\n", "a\nb\n").added, 0);
        assert_eq!(diff("a", "a\n").removed, 0);

        // Uma linha trocada no meio, com três linhas de contexto em volta.
        let before = "1\n2\n3\n4\n5\n6\n7\n8\n9\n10\n";
        let after = "1\n2\n3\n4\n5\nX\n7\n8\n9\n10\n";
        let shown = diff(before, after);
        assert_eq!(
            shown.lines,
            vec![
                Line::Gap(2),
                Line::Same("3".into()),
                Line::Same("4".into()),
                Line::Same("5".into()),
                Line::Removed("6".into()),
                Line::Added("X".into()),
                Line::Same("7".into()),
                Line::Same("8".into()),
                Line::Same("9".into()),
                Line::Gap(1),
            ]
        );
        assert_eq!((shown.added, shown.removed), (1, 1));

        // Saída vem antes de entrada, como em qualquer comparador.
        assert_eq!(
            diff("a\nb\nc\n", "a\nB\nc\n").lines,
            vec![
                Line::Same("a".into()),
                Line::Removed("b".into()),
                Line::Added("B".into()),
                Line::Same("c".into()),
            ]
        );
        // Só entrou.
        assert_eq!(
            diff("a\nc\n", "a\nb\nc\n").lines,
            vec![
                Line::Same("a".into()),
                Line::Added("b".into()),
                Line::Same("c".into()),
            ]
        );
        // Só saiu.
        assert_eq!(
            diff("a\nb\nc\n", "a\nc\n").lines,
            vec![
                Line::Same("a".into()),
                Line::Removed("b".into()),
                Line::Same("c".into()),
            ]
        );
    }

    #[test]
    fn the_difference_takes_the_old_text_to_the_new_one() {
        // O texto de antes é o que a diferença mostra como igual, deixado de
        // fora e saída; o de depois é o que mostra como igual, deixado de fora
        // e entrada. Se os dois batem com os textos verdadeiros, a comparação
        // não perdeu nem inventou linha.
        let rebuilt = |diff: &Diff, old: &[&str], want_old: bool| -> Vec<String> {
            let (mut out, mut i) = (Vec::new(), 0);
            for line in &diff.lines {
                match line {
                    Line::Gap(count) => {
                        out.extend(old[i..i + count].iter().map(|text| text.to_string()));
                        i += count;
                    }
                    Line::Same(_) => {
                        out.push(old[i].to_string());
                        i += 1;
                    }
                    Line::Removed(text) => {
                        if want_old {
                            out.push(text.clone());
                        }
                        i += 1;
                    }
                    Line::Added(text) => {
                        if !want_old {
                            out.push(text.clone());
                        }
                    }
                }
            }
            out
        };
        let numbered =
            |count: usize| -> String { (1..=count).map(|n| format!("linha {n}\n")).collect() };
        let mut edited = numbered(60);
        edited = edited
            .replace("linha 10\n", "")
            .replace("linha 20\n", "")
            .replace("linha 30\n", "linha 30\nNOVA\n")
            .replace("linha 45\n", "TROCADA\n");
        let swap = "a\nb\nc\n".replace("b\nc", "c\nb");
        for (before, after) in [
            (String::new(), "a\nb\n".to_string()),
            ("a\nb\nc\n".to_string(), swap),
            (numbered(60), edited),
            // Trecho grande demais para comparar linha a linha.
            (numbered(2200), "outra\n".repeat(2200)),
        ] {
            let diff = diff(&before, &after);
            let old: Vec<&str> = before.lines().collect();
            let new: Vec<&str> = after.lines().collect();
            assert_eq!(rebuilt(&diff, &old, true), old, "texto de antes");
            assert_eq!(rebuilt(&diff, &old, false), new, "texto de depois");
        }
        // No trecho grande, tudo conta como trocado.
        let big = diff(&numbered(2200), &"outra\n".repeat(2200));
        assert_eq!((big.added, big.removed), (2200, 2200));
        // Um pouco menor, a comparação acha a menor diferença do mesmo jeito.
        let edge = diff(&numbered(2000), &"outra\n".repeat(2000));
        assert_eq!((edge.added, edge.removed), (2000, 2000));
    }

    #[test]
    fn the_difference_of_each_change_is_read_once() {
        let (root, folder, file) = setup();
        let change = recorded(&folder, &file, b"linha 1\r\nLINHA 2\r\nlinha 3\r\n");
        let mut cache = DiffCache::new();
        assert_eq!(
            cache.show(&change).as_ref(),
            &Shown::Missing,
            "sem pasta, não há cópia"
        );
        cache.watch(Some(folder.clone()));
        let shown = cache.show(&change);
        let Shown::Diff(diff) = shown.as_ref() else {
            panic!("esperava a diferença")
        };
        assert_eq!((diff.added, diff.removed), (1, 1));
        // Guardada: as cópias podem sumir que a diferença continua na tela.
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(matches!(cache.show(&change).as_ref(), Shown::Diff(_)));
        // Outra conversa: começa de novo.
        cache.watch(Some(root.join("c2")));
        assert_eq!(cache.show(&change).as_ref(), &Shown::Missing);

        // Arquivo que não é texto.
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join(format!("{}.before", change.id)),
            [0xFF, 0x00, 0x01],
        )
        .unwrap();
        std::fs::write(folder.join(format!("{}.after", change.id)), b"texto").unwrap();
        cache.watch(Some(root.join("c3")));
        cache.watch(Some(folder.clone()));
        assert_eq!(cache.show(&change).as_ref(), &Shown::Binary);
        // Arquivo criado: compara com vazio (e tem o próprio registro).
        let created = FileChange {
            id: "novo".to_string(),
            created: true,
            ..change.clone()
        };
        std::fs::write(folder.join("novo.after"), b"texto").unwrap();
        assert!(matches!(
            cache.show(&created).as_ref(),
            Shown::Diff(Diff {
                added: 1,
                removed: 0,
                ..
            })
        ));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Uma cópia com o tamanho e a data dados.
    fn copy_at(path: &Path, size: usize, seconds: u64) {
        std::fs::write(path, vec![0u8; size]).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn tidy_removes_the_copies_of_conversations_that_are_gone() {
        let root = std::env::temp_dir().join(format!("glm-desktop-{}", crate::model::new_id()));
        let changes = root.join("changes");
        for name in ["c1", "c2", "orphan"] {
            std::fs::create_dir_all(changes.join(name)).unwrap();
            std::fs::write(changes.join(name).join("a.before"), b"x").unwrap();
            std::fs::write(changes.join(name).join("a.after"), b"x").unwrap();
        }
        std::fs::write(changes.join("aviso.txt"), b"x").unwrap();

        let cleaned = tidy(&changes, &["c1".to_string()]).unwrap();
        assert_eq!(
            cleaned,
            Cleaned {
                folders: 3,
                files: 0
            }
        );
        assert_eq!(names(&changes), ["c1"]);
        assert_eq!(names(&changes.join("c1")), ["a.after", "a.before"]);
        // Pasta que ainda não existe: nada a fazer, e sem erro.
        let not_yet = root.join("appdata/changes");
        assert_eq!(tidy(&not_yet, &[]).unwrap(), Cleaned::default());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn tidy_never_works_outside_the_copies_folder() {
        let root = std::env::temp_dir().join(format!("glm-desktop-{}", crate::model::new_id()));
        let conversations = root.join("conversations");
        std::fs::create_dir_all(&conversations).unwrap();
        std::fs::write(conversations.join("a1.json"), b"{}").unwrap();
        assert!(tidy(&root, &[]).is_err());
        assert!(tidy(&conversations, &[]).is_err());
        assert!(conversations.join("a1.json").exists(), "nada foi apagado");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn past_the_size_limit_the_oldest_copies_go() {
        let root = std::env::temp_dir().join(format!("glm-desktop-{}", crate::model::new_id()));
        let changes = root.join("changes");
        let folder = changes.join("c1");
        std::fs::create_dir_all(&folder).unwrap();
        copy_at(&folder.join("a.bin"), 300, 100);
        copy_at(&folder.join("b.bin"), 200, 200);
        copy_at(&folder.join("c.bin"), 100, 300);

        // No limite, nada sai.
        let cleaned = tidy_with_limit(&changes, &["c1".to_string()], 600).unwrap();
        assert_eq!(cleaned, Cleaned::default());
        assert_eq!(names(&folder), ["a.bin", "b.bin", "c.bin"]);

        // Passando do limite, saem as mais antigas até dar a metade (250).
        let cleaned = tidy_with_limit(&changes, &["c1".to_string()], 500).unwrap();
        assert_eq!(
            cleaned,
            Cleaned {
                folders: 0,
                files: 2
            }
        );
        assert_eq!(names(&folder), ["c.bin"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
