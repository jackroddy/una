use std::fs;
use std::path::{Component, Path, PathBuf};

use super::PickMode;
use super::filter::{Ls, Sort};
use super::glob;
use crate::folder::Entry;

/// The characters bash escapes with a backslash when completion
/// inserts a file name, from its `default_filename_quote_characters`.
/// A `~` is escaped only first in a name.
const SPECIAL: &str = " \t\n\\\"'@<>=;|&()#$`?*[!:{";

/// One word of a line.
#[derive(Clone, PartialEq, Debug, Default)]
pub(crate) struct Word {
    /// The text with quotes and escapes removed.
    pub text: String,

    /// The text as a glob, with each quoted `*`, `?`, `[` and `\`
    /// escaped by a backslash.
    pub pattern: String,

    /// Where the word starts and ends in the line, in bytes.
    pub start: usize,
    pub end: usize,

    /// Where the part after the word's last `/` starts in the line, or
    /// `start` when it has none.
    pub name_start: usize,

    /// The word starts with a `~` to expand to the home folder.
    pub tilde: bool,
}

/// A line split into words.
#[derive(PartialEq, Debug)]
pub(crate) struct Split {
    pub words: Vec<Word>,

    /// The quote left open at the end of the line, and where it opened.
    pub open: Option<(char, usize)>,
}

/// What a line asks for.
#[derive(PartialEq, Debug)]
pub(crate) enum Command {
    Nothing,
    Cd(Target),

    /// `cd -`, back to the last folder.
    Back,
    Ls(Ls),
    Touch(Target),

    /// A bare path or glob.
    Open(Target),
}

/// A path a command names.
#[derive(PartialEq, Debug)]
pub(crate) struct Target {
    /// The word as it was typed, for error lines.
    pub typed: String,

    /// The path, or the folder `glob` is matched in.
    pub path: PathBuf,

    /// The glob in the path's last part.
    pub glob: Option<String>,
}

/// What running a command does to the picker.
#[derive(PartialEq, Debug)]
pub(crate) enum Outcome {
    Nothing,

    /// Open this folder. The folder left becomes the one `cd -` opens.
    Open(PathBuf),

    /// Show the entries this way.
    Ls(Ls),

    /// The picker's answer.
    Chosen(Vec<PathBuf>),

    /// Ask this in the scrollback, and pass the reply to `Confirm::answer`.
    Confirm(Confirm),

    /// A file was made, so the folder needs listing again.
    Made(PathBuf),

    /// A line for the scrollback.
    Error(String),
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Confirm {
    /// Save to a file that does not exist yet.
    Create(PathBuf),
    Overwrite(PathBuf),

    /// Empty a file that `touch` named.
    Empty(PathBuf),
}

/// Splits `line` into words with bash's quoting: single quotes, double
/// quotes and backslash escapes.
pub(crate) fn split(line: &str) -> Split {
    let mut words = Vec::new();
    let mut word: Option<Word> = None;
    let mut quote: Option<(char, usize)> = None;
    let mut chars = line.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if quote.is_none() && matches!(c, ' ' | '\t') {
            if let Some(mut done) = word.take() {
                done.end = i;
                words.push(finish(done));
            }
            continue;
        }
        let current = word.get_or_insert_with(|| Word {
            start: i,
            name_start: i,
            ..Word::default()
        });
        match (quote.map(|(q, _)| q), c) {
            (None, '\'' | '"') => quote = Some((c, i)),
            (None, '\\') => match chars.next() {
                Some((j, next)) => push(current, next, true, j),
                None => push(current, '\\', true, i),
            },
            (None, _) => push(current, c, false, i),
            (Some('\''), '\'') | (Some('"'), '"') => quote = None,
            (Some('"'), '\\') => match chars.peek() {
                Some(&(j, next)) if matches!(next, '$' | '`' | '"' | '\\') => {
                    chars.next();
                    push(current, next, true, j);
                }
                _ => push(current, '\\', true, i),
            },
            (Some(_), _) => push(current, c, true, i),
        }
    }
    if let Some(mut done) = word.take() {
        done.end = line.len();
        words.push(finish(done));
    }
    Split { words, open: quote }
}

fn push(word: &mut Word, c: char, quoted: bool, at: usize) {
    if word.text.is_empty() && !quoted && c == '~' {
        word.tilde = true;
    }
    if quoted && matches!(c, '*' | '?' | '[' | '\\') {
        word.pattern.push('\\');
    }
    word.text.push(c);
    word.pattern.push(c);
    if c == '/' {
        word.name_start = at + 1;
    }
}

fn finish(mut word: Word) -> Word {
    word.tilde &= word.text == "~" || word.text.starts_with("~/");
    word
}

/// `name` escaped the way bash completion inserts it, inside the quote
/// left open, if any.
pub(crate) fn escape(name: &str, quote: Option<char>) -> String {
    let mut escaped = String::with_capacity(name.len());
    for (i, c) in name.char_indices() {
        match quote {
            None if SPECIAL.contains(c) || (c == '~' && i == 0) => {
                escaped.push('\\');
                escaped.push(c);
            }
            Some('"') if matches!(c, '"' | '\\' | '$' | '`') => {
                escaped.push('\\');
                escaped.push(c);
            }
            Some('\'') if c == '\'' => escaped.push_str("'\\''"),
            _ => escaped.push(c),
        }
    }
    escaped
}

/// The path `text` names from `folder`, with a leading `~` expanded
/// when `tilde` is set, and each `.` and `..` taken out.
pub(crate) fn resolve(folder: &Path, home: Option<&Path>, text: &str, tilde: bool) -> PathBuf {
    let joined = match home {
        Some(home) if tilde => home.join(text[1..].trim_start_matches('/')),
        _ => folder.join(text),
    };

    // `..` drops the last part as written, as `cd` does by default,
    // rather than following a link back to where it points
    let mut path = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                path.pop();
            }
            part => path.push(part),
        }
    }
    path
}

/// `path` as the scrollback shows it, with the home folder as `~`.
pub(crate) fn shown(path: &Path, home: Option<&Path>) -> String {
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

/// The name the prompt shows for `folder`.
pub(crate) fn prompt_name(folder: &Path, home: Option<&Path>) -> String {
    if home == Some(folder) {
        return "~".to_string();
    }
    match folder.file_name() {
        Some(name) => name.to_string_lossy().into_owned(),
        None => "/".to_string(),
    }
}

/// Reads `line` as a command, with paths taken from `folder`. An error
/// is the line the scrollback prints.
pub(crate) fn parse(line: &str, folder: &Path, home: Option<&Path>) -> Result<Command, String> {
    let split = split(line);
    if let Some((quote, _)) = split.open {
        return Err(format!("missing closing {quote}"));
    }
    let Some((first, rest)) = split.words.split_first() else {
        return Ok(Command::Nothing);
    };
    let target = |word: &Word, globs: bool| target(line, word, folder, home, globs);
    match first.text.as_str() {
        "cd" => match rest {
            [] => match home {
                Some(home) => Ok(Command::Cd(Target {
                    typed: "~".to_string(),
                    path: home.to_path_buf(),
                    glob: None,
                })),
                None => Err("cd: HOME not set".to_string()),
            },
            [word] if word.text == "-" => Ok(Command::Back),
            [word] => Ok(Command::Cd(target(word, true))),
            _ => Err("cd: too many arguments".to_string()),
        },
        "ls" => parse_ls(line, rest).map(Command::Ls),
        "touch" => match rest {
            [] => Err("touch: missing file operand".to_string()),
            [word] => Ok(Command::Touch(target(word, false))),
            _ => Err("touch: one name at a time".to_string()),
        },
        _ if rest.is_empty() => Ok(Command::Open(target(first, true))),
        command => Err(format!("{command}: command not found")),
    }
}

fn target(line: &str, word: &Word, folder: &Path, home: Option<&Path>, globs: bool) -> Target {
    let typed = line[word.start..word.end].to_string();
    let last = &word.pattern[word.pattern.rfind('/').map_or(0, |i| i + 1)..];
    if globs && glob::is_glob(last) {
        let cut = word.text.rfind('/').map_or(0, |i| i + 1);
        Target {
            typed,
            path: resolve(folder, home, &word.text[..cut], word.tilde),
            glob: Some(last.to_string()),
        }
    } else {
        Target {
            typed,
            path: resolve(folder, home, &word.text, word.tilde),
            glob: None,
        }
    }
}

fn parse_ls(line: &str, words: &[Word]) -> Result<Ls, String> {
    let mut ls = Ls::default();
    for word in words {
        if word.text.len() > 1 && word.text.starts_with('-') {
            for flag in word.text[1..].chars() {
                match flag {
                    'a' => ls.hidden = true,
                    'l' => ls.long = true,
                    't' => ls.sort = Sort::Time,
                    'S' => ls.sort = Sort::Size,
                    _ => return Err(format!("ls: invalid option -- '{flag}'")),
                }
            }
        } else if word.text.contains('/') {
            let typed = &line[word.start..word.end];
            return Err(format!("ls: only names in this folder: {typed}"));
        } else {
            ls.patterns.push(word.pattern.clone());
        }
    }
    Ok(ls)
}

/// Runs `command`. `last` is the folder `cd -` goes back to, and
/// `entries` gives a folder's entries for a glob to match.
pub(crate) fn run(
    command: Command,
    mode: PickMode,
    last: Option<&Path>,
    entries: &dyn Fn(&Path) -> Vec<Entry>,
) -> Outcome {
    match command {
        Command::Nothing => Outcome::Nothing,
        Command::Back => match last {
            Some(last) => Outcome::Open(last.to_path_buf()),
            None => Outcome::Error("cd: no last folder".to_string()),
        },
        Command::Cd(target) => cd(target, entries),
        Command::Ls(ls) => Outcome::Ls(ls),
        Command::Touch(target) => touch(target),
        Command::Open(target) => open(target, mode, entries),
    }
}

fn cd(target: Target, entries: &dyn Fn(&Path) -> Vec<Entry>) -> Outcome {
    let missing = || Outcome::Error(format!("cd: no such folder: {}", target.typed));
    let path = match &target.glob {
        None => target.path.clone(),
        Some(glob) => {
            let found = expand(&target.path, glob, entries);
            let mut folders = found.into_iter().filter(|(_, folder)| *folder);
            match (folders.next(), folders.next()) {
                (Some((path, _)), None) => path,
                (None, _) => return missing(),
                (Some(_), Some(_)) => return Outcome::Error("cd: too many arguments".to_string()),
            }
        }
    };
    match fs::metadata(&path) {
        Ok(metadata) if metadata.is_dir() => Outcome::Open(path),
        Ok(_) => Outcome::Error(format!("cd: not a folder: {}", target.typed)),
        Err(_) => missing(),
    }
}

fn open(target: Target, mode: PickMode, entries: &dyn Fn(&Path) -> Vec<Entry>) -> Outcome {
    let typed = &target.typed;
    let path = match &target.glob {
        None => target.path.clone(),
        Some(glob) => {
            let found = expand(&target.path, glob, entries);
            if mode == PickMode::OpenMany {
                let files: Vec<PathBuf> = (found.into_iter())
                    .filter(|(_, folder)| !folder)
                    .map(|(path, _)| path)
                    .collect();
                if files.is_empty() {
                    return Outcome::Error(format!("no match: {typed}"));
                }
                return Outcome::Chosen(files);
            }
            match found.as_slice() {
                [(path, _)] => path.clone(),
                [] => return Outcome::Error(format!("no match: {typed}")),
                _ => return Outcome::Error(format!("more than one match: {typed}")),
            }
        }
    };
    match (fs::metadata(&path), mode) {
        (Ok(metadata), PickMode::Folder) if metadata.is_dir() => Outcome::Chosen(vec![path]),
        (Ok(metadata), _) if metadata.is_dir() => Outcome::Open(path),
        (Ok(_), PickMode::Folder) => Outcome::Error(format!("not a folder: {typed}")),
        (Ok(_), PickMode::Save) => Outcome::Confirm(Confirm::Overwrite(path)),
        (Ok(_), _) => Outcome::Chosen(vec![path]),
        (Err(_), PickMode::Save) => match path.parent() {
            Some(parent) if parent.is_dir() => Outcome::Confirm(Confirm::Create(path)),
            _ => Outcome::Error(format!("no such folder for {typed}")),
        },
        (Err(_), _) => Outcome::Error(format!("no such file or folder: {typed}")),
    }
}

fn touch(target: Target) -> Outcome {
    let typed = &target.typed;
    match fs::metadata(&target.path) {
        Ok(metadata) if metadata.is_dir() => Outcome::Error(format!("touch: is a folder: {typed}")),
        Ok(_) => Outcome::Confirm(Confirm::Empty(target.path)),
        Err(_) => {
            let made = fs::File::options()
                .write(true)
                .create_new(true)
                .open(&target.path);
            match made {
                Ok(_) => Outcome::Made(target.path),
                Err(error) => Outcome::Error(format!("touch: cannot make {typed}: {error}")),
            }
        }
    }
}

/// The paths in `folder` whose names match `glob`, each with whether it
/// is a folder, in the listing's order.
fn expand(
    folder: &Path,
    glob: &str,
    entries: &dyn Fn(&Path) -> Vec<Entry>,
) -> Vec<(PathBuf, bool)> {
    (entries(folder).iter())
        .filter(|entry| glob::matches(glob, &entry.name))
        .map(|entry| (folder.join(&entry.name), entry.is_folder()))
        .collect()
}

impl Confirm {
    /// The question the scrollback asks.
    pub(crate) fn question(&self, home: Option<&Path>) -> String {
        match self {
            Confirm::Create(path) => format!("create {}? [y/N]", shown(path, home)),
            Confirm::Overwrite(path) => format!("overwrite {}? [y/N]", shown(path, home)),
            Confirm::Empty(path) => format!("empty {}? [y/N]", shown(path, home)),
        }
    }

    /// What the reply does: `yes` goes ahead, and no does nothing.
    pub(crate) fn answer(self, yes: bool) -> Outcome {
        if !yes {
            return Outcome::Nothing;
        }
        match self {
            Confirm::Create(path) | Confirm::Overwrite(path) => Outcome::Chosen(vec![path]),
            Confirm::Empty(path) => match fs::File::create(&path) {
                Ok(_) => Outcome::Made(path),
                Err(error) => {
                    Outcome::Error(format!("touch: cannot empty {}: {error}", path.display()))
                }
            },
        }
    }
}

/// The reply a key gives a confirmation: y for yes, and n or Enter,
/// passed as `""`, for no. Any other key is no reply.
pub(crate) fn reply(key: &str) -> Option<bool> {
    match key {
        "y" | "Y" => Some(true),
        "n" | "N" | "" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::Folder;
    use crate::folder::tests::scratch_dir;

    fn texts(line: &str) -> Vec<String> {
        split(line)
            .words
            .into_iter()
            .map(|word| word.text)
            .collect()
    }

    #[test]
    fn words_split_on_blanks_and_keep_quoted_and_escaped_blanks() {
        assert_eq!(texts("cd  my\\ dir"), ["cd", "my dir"]);
        assert_eq!(texts("cd 'a b'\"c d\"e"), ["cd", "a bc de"]);
        assert_eq!(texts("  "), Vec::<String>::new());
    }

    #[test]
    fn double_quotes_keep_a_backslash_unless_it_escapes_a_special_character() {
        assert_eq!(texts(r#""a\"b\\c\d""#), [r#"a"b\c\d"#]);
        assert_eq!(texts(r"'a\b'"), [r"a\b"]);
    }

    #[test]
    fn an_unclosed_quote_is_reported_with_where_it_opened() {
        let line = split("cd \"my fi");
        assert_eq!(line.open, Some(('"', 3)));
        assert_eq!(line.words[1].text, "my fi");
    }

    #[test]
    fn quoted_glob_characters_are_escaped_in_the_pattern() {
        let words = split("'*'.pdf *.pdf").words;
        assert_eq!(words[0].pattern, "\\*.pdf");
        assert_eq!(words[1].pattern, "*.pdf");
    }

    #[test]
    fn a_word_records_where_its_last_part_starts() {
        let words = split("cd ~/a\\ b/c").words;
        let word = &words[1];
        assert_eq!(&"cd ~/a\\ b/c"[word.name_start..], "c");
        assert!(word.tilde);
        assert!(!split("'~'/x").words[0].tilde);
        assert!(!split("~x").words[0].tilde);
    }

    #[test]
    fn escape_inserts_a_name_the_way_bash_completion_does() {
        assert_eq!(escape("my file (1).pdf", None), "my\\ file\\ \\(1\\).pdf");
        assert_eq!(escape("~a~", None), "\\~a~");
        assert_eq!(escape("a \"b\"", Some('"')), "a \\\"b\\\"");
        assert_eq!(escape("it's", Some('\'')), "it'\\''s");
        let escaped = escape("a b*?[c]$", None);
        assert_eq!(split(&escaped).words[0].text, "a b*?[c]$");
    }

    #[test]
    fn paths_expand_the_tilde_and_take_out_dots() {
        let home = Path::new("/home/jack");
        let here = Path::new("/home/jack/notes");
        let path = |text: &str, tilde| resolve(here, Some(home), text, tilde);
        assert_eq!(path("~", true), Path::new("/home/jack"));
        assert_eq!(path("~/a/../b", true), Path::new("/home/jack/b"));
        assert_eq!(path("../..", false), Path::new("/home"));
        assert_eq!(path("./x/.", false), Path::new("/home/jack/notes/x"));
        assert_eq!(path("/../etc", false), Path::new("/etc"));
        assert_eq!(path("~", false), Path::new("/home/jack/notes/~"));
    }

    #[test]
    fn the_prompt_and_the_scrollback_show_home_as_a_tilde() {
        let home = Some(Path::new("/home/jack"));
        assert_eq!(prompt_name(Path::new("/home/jack"), home), "~");
        assert_eq!(prompt_name(Path::new("/home/jack/notes"), home), "notes");
        assert_eq!(prompt_name(Path::new("/"), home), "/");
        assert_eq!(shown(Path::new("/home/jack/a.pdf"), home), "~/a.pdf");
        assert_eq!(shown(Path::new("/etc"), home), "/etc");
    }

    fn parsed(line: &str) -> Result<Command, String> {
        parse(
            line,
            Path::new("/home/jack/notes"),
            Some(Path::new("/home/jack")),
        )
    }

    fn target(path: &str, typed: &str, glob: Option<&str>) -> Target {
        Target {
            typed: typed.to_string(),
            path: PathBuf::from(path),
            glob: glob.map(str::to_string),
        }
    }

    #[test]
    fn cd_takes_a_path_a_dash_or_nothing() {
        let cd = |path, typed| Ok(Command::Cd(target(path, typed, None)));
        assert_eq!(parsed("cd drafts"), cd("/home/jack/notes/drafts", "drafts"));
        assert_eq!(parsed("cd"), cd("/home/jack", "~"));
        assert_eq!(
            parsed("cd 'my dir'"),
            cd("/home/jack/notes/my dir", "'my dir'")
        );
        assert_eq!(parsed("cd -"), Ok(Command::Back));
        assert_eq!(parsed("cd a b"), Err("cd: too many arguments".to_string()));
    }

    #[test]
    fn ls_takes_combined_flags_and_patterns() {
        let ls = |hidden, long, sort, patterns: &[&str]| {
            Ok(Command::Ls(Ls {
                hidden,
                long,
                sort,
                patterns: patterns.iter().map(|p| p.to_string()).collect(),
            }))
        };
        assert_eq!(parsed("ls"), ls(false, false, Sort::Name, &[]));
        assert_eq!(parsed("ls -al"), ls(true, true, Sort::Name, &[]));
        assert_eq!(
            parsed("ls -t *.pdf"),
            ls(false, false, Sort::Time, &["*.pdf"])
        );
        assert_eq!(
            parsed("ls -S -a a* b?"),
            ls(true, false, Sort::Size, &["a*", "b?"])
        );
        assert_eq!(
            parsed("ls -x"),
            Err("ls: invalid option -- 'x'".to_string())
        );
        let other = Err("ls: only names in this folder: ../*.pdf".to_string());
        assert_eq!(parsed("ls ../*.pdf"), other);
    }

    #[test]
    fn a_bare_word_is_a_path_or_a_glob_in_its_last_part() {
        let open = |path, typed, glob| Ok(Command::Open(target(path, typed, glob)));
        assert_eq!(
            parsed("a.pdf"),
            open("/home/jack/notes/a.pdf", "a.pdf", None)
        );
        assert_eq!(
            parsed("*.pdf"),
            open("/home/jack/notes", "*.pdf", Some("*.pdf"))
        );
        assert_eq!(parsed("~/x/c*"), open("/home/jack/x", "~/x/c*", Some("c*")));
        assert_eq!(
            parsed("'*.pdf'"),
            open("/home/jack/notes/*.pdf", "'*.pdf'", None)
        );
    }

    #[test]
    fn anything_else_is_an_error_line() {
        assert_eq!(parsed("rm -rf x"), Err("rm: command not found".to_string()));
        assert_eq!(
            parsed("touch"),
            Err("touch: missing file operand".to_string())
        );
        assert_eq!(parsed("cd \"x"), Err("missing closing \"".to_string()));
        assert_eq!(parsed(""), Ok(Command::Nothing));
    }

    /// A folder holding `a.pdf`, `b.pdf`, `notes.txt` and a folder `drafts`.
    fn fixture(name: &str) -> (PathBuf, Folder) {
        let dir = scratch_dir(name);
        for file in ["a.pdf", "b.pdf", "notes.txt"] {
            fs::write(dir.join(file), "").unwrap();
        }
        fs::create_dir(dir.join("drafts")).unwrap();
        let folder = Folder::list_now(&dir);
        (dir, folder)
    }

    fn ran(line: &str, mode: PickMode, dir: &Path, folder: &Folder) -> Outcome {
        match parse(line, dir, None) {
            Ok(command) => {
                let entries = |path: &Path| match path == dir {
                    true => folder.entries().to_vec(),
                    false => Folder::list_now(path).entries().to_vec(),
                };
                run(command, mode, Some(Path::new("/")), &entries)
            }
            Err(error) => Outcome::Error(error),
        }
    }

    #[test]
    fn cd_opens_a_folder_and_reports_one_that_is_missing() {
        let (dir, folder) = fixture("cd");
        let run = |line| ran(line, PickMode::Open, &dir, &folder);
        assert_eq!(run("cd drafts"), Outcome::Open(dir.join("drafts")));
        assert_eq!(run("cd dr*"), Outcome::Open(dir.join("drafts")));
        assert_eq!(run("cd -"), Outcome::Open(PathBuf::from("/")));
        let missing = Outcome::Error("cd: no such folder: nope".to_string());
        assert_eq!(run("cd nope"), missing);
        let file = Outcome::Error("cd: not a folder: a.pdf".to_string());
        assert_eq!(run("cd a.pdf"), file);
    }

    #[test]
    fn a_path_opens_a_folder_or_chooses_a_file() {
        let (dir, folder) = fixture("open");
        let run = |line, mode| ran(line, mode, &dir, &folder);
        assert_eq!(
            run("drafts", PickMode::Open),
            Outcome::Open(dir.join("drafts"))
        );
        assert_eq!(
            run("a.pdf", PickMode::Open),
            Outcome::Chosen(vec![dir.join("a.pdf")])
        );
        assert_eq!(
            run("drafts", PickMode::Folder),
            Outcome::Chosen(vec![dir.join("drafts")])
        );
        let error = Outcome::Error("no such file or folder: x.pdf".to_string());
        assert_eq!(run("x.pdf", PickMode::Open), error);
    }

    #[test]
    fn a_glob_chooses_every_matching_file_in_open_many() {
        let (dir, folder) = fixture("glob");
        let run = |line, mode| ran(line, mode, &dir, &folder);
        let both = vec![dir.join("a.pdf"), dir.join("b.pdf")];
        assert_eq!(run("*.PDF", PickMode::OpenMany), Outcome::Chosen(both));
        let many = Outcome::Error("more than one match: *.pdf".to_string());
        assert_eq!(run("*.pdf", PickMode::Open), many);
        assert_eq!(
            run("n*", PickMode::Open),
            Outcome::Chosen(vec![dir.join("notes.txt")])
        );
        let none = Outcome::Error("no match: *.doc".to_string());
        assert_eq!(run("*.doc", PickMode::OpenMany), none);
    }

    #[test]
    fn saving_asks_to_confirm_a_new_file_or_an_overwrite() {
        let (dir, folder) = fixture("save");
        let run = |line| ran(line, PickMode::Save, &dir, &folder);
        let overwrite = Confirm::Overwrite(dir.join("a.pdf"));
        assert_eq!(run("a.pdf"), Outcome::Confirm(overwrite.clone()));
        let create = Confirm::Create(dir.join("new.pdf"));
        assert_eq!(run("new.pdf"), Outcome::Confirm(create.clone()));
        let error = Outcome::Error("no such folder for nope/new.pdf".to_string());
        assert_eq!(run("nope/new.pdf"), error);

        let home = Some(dir.as_path());
        assert_eq!(overwrite.question(home), "overwrite ~/a.pdf? [y/N]");
        assert_eq!(create.question(home), "create ~/new.pdf? [y/N]");
        assert_eq!(overwrite.clone().answer(false), Outcome::Nothing);
        assert_eq!(
            overwrite.answer(true),
            Outcome::Chosen(vec![dir.join("a.pdf")])
        );
    }

    #[test]
    fn touch_makes_a_file_and_confirms_before_emptying_one_that_exists() {
        let (dir, folder) = fixture("touch");
        let run = |line| ran(line, PickMode::Open, &dir, &folder);
        assert_eq!(run("touch new.txt"), Outcome::Made(dir.join("new.txt")));
        assert!(dir.join("new.txt").is_file());

        fs::write(dir.join("full.txt"), "text").unwrap();
        let empty = Confirm::Empty(dir.join("full.txt"));
        assert_eq!(run("touch full.txt"), Outcome::Confirm(empty.clone()));
        assert_eq!(fs::read_to_string(dir.join("full.txt")).unwrap(), "text");
        assert_eq!(empty.answer(true), Outcome::Made(dir.join("full.txt")));
        assert_eq!(fs::read_to_string(dir.join("full.txt")).unwrap(), "");
    }

    #[test]
    fn a_confirmation_takes_y_for_yes_and_n_or_enter_for_no() {
        assert_eq!(reply("y"), Some(true));
        assert_eq!(reply("Y"), Some(true));
        assert_eq!(reply("n"), Some(false));
        assert_eq!(reply(""), Some(false));
        assert_eq!(reply("x"), None);
    }
}
