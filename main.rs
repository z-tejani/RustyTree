use std::collections::HashSet;
use std::fs;
use std::io::{self, Write, BufWriter};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

mod cli {
    #[derive(Debug)]
    pub struct Args {
        pub path: String,
        pub max_depth: Option<usize>,
        pub all: bool,           // -a: show hidden files
        pub dirs_only: bool,     // -d: directories only
        pub show_size: bool,     // -s: show sizes
        pub show_perms: bool,    // -p: show permissions
        pub show_date: bool,     // -D: show last modified date
        pub colorize: bool,      // --color
        pub no_color: bool,      // --no-color
        pub git_ignore: bool,    // --gitignore
        pub pattern: Option<String>, // -P: include pattern (glob-like)
        pub exclude: Option<String>, // -I: exclude pattern
        pub sort_by_size: bool,  // --sort=size
        pub reverse: bool,       // --reverse
        pub full_path: bool,     // -f: full path prefix
        pub inodes: bool,        // -i: print inode number
        pub json: bool,          // --json
        pub filelimit: Option<usize>, // --filelimit
    }

    impl Default for Args {
        fn default() -> Self {
            Args {
                path: ".".to_string(),
                max_depth: None,
                all: false,
                dirs_only: false,
                show_size: false,
                show_perms: false,
                show_date: false,
                colorize: true,
                no_color: false,
                git_ignore: false,
                pattern: None,
                exclude: None,
                sort_by_size: false,
                reverse: false,
                full_path: false,
                inodes: false,
                json: false,
                filelimit: None,
            }
        }
    }

    pub fn parse() -> Args {
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let mut args = Args::default();
        let mut i = 0;
        while i < raw.len() {
            match raw[i].as_str() {
                "-a" | "--all"        => args.all = true,
                "-d" | "--dirs-only" => args.dirs_only = true,
                "-s" | "--size"       => args.show_size = true,
                "-p" | "--perms"      => args.show_perms = true,
                "-D" | "--date"       => args.show_date = true,
                "--no-color"          => { args.colorize = false; args.no_color = true; }
                "--color"             => args.colorize = true,
                "--gitignore"         => args.git_ignore = true,
                "--sort=size"         => args.sort_by_size = true,
                "--reverse"           => args.reverse = true,
                "-f" | "--full-path"  => args.full_path = true,
                "-i" | "--inodes"     => args.inodes = true,
                "--json"              => { args.json = true; args.colorize = false; }
                "-h" | "--help"       => { print_help(); std::process::exit(0); }
                "-V" | "--version"    => { println!("rtree 1.0.0"); std::process::exit(0); }
                s if s.starts_with("-L") => {
                    let depth = s[2..].parse().unwrap_or(0);
                    args.max_depth = Some(depth);
                }
                "-L" => {
                    i += 1;
                    if let Some(v) = raw.get(i) {
                        args.max_depth = Some(v.parse().unwrap_or(usize::MAX));
                    }
                }
                s if s.starts_with("-P") => args.pattern = Some(s[2..].to_string()),
                "-P" => { i += 1; args.pattern = raw.get(i).cloned(); }
                s if s.starts_with("-I") => args.exclude = Some(s[2..].to_string()),
                "-I" => { i += 1; args.exclude = raw.get(i).cloned(); }
                s if s.starts_with("--filelimit=") => {
                    args.filelimit = s[12..].parse().ok();
                }
                "--filelimit" => { i += 1; args.filelimit = raw.get(i).and_then(|v| v.parse().ok()); }
                s if !s.starts_with('-') => args.path = s.to_string(),
                _ => {}
            }
            i += 1;
        }
        // auto-disable color if not a tty
        if !args.no_color && !is_tty() {
            args.colorize = false;
        }
        args
    }

    fn is_tty() -> bool {
        unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 }
    }

    fn print_help() {
        println!(
r#"rtree — a fast `tree` replacement written in Rust

USAGE:
    rtree [OPTIONS] [PATH]

OPTIONS:
    -a, --all            Show hidden files
    -d, --dirs-only      List directories only
    -L <N>               Max display depth
    -s, --size           Show file sizes
    -p, --perms          Show file permissions
    -D, --date           Show last-modified date
    -f, --full-path      Print full path prefix for each file
    -i, --inodes         Print inode number
    -P <pattern>         Include only files matching pattern (glob)
    -I <pattern>         Exclude files matching pattern (glob)
    --gitignore          Respect .gitignore files
    --sort=size          Sort by size (largest first)
    --reverse            Reverse sort order
    --filelimit=N        Skip directories with more than N entries
    --color / --no-color Force color on/off
    --json               Output as JSON
    -h, --help           Print help
    -V, --version        Print version"#
        );
    }
}

// ── ANSI color helpers ──────────────────────────────────────────────────────
mod color {
    pub const RESET:   &str = "\x1b[0m";
    pub const BOLD:    &str = "\x1b[1m";
    pub const BLUE:    &str = "\x1b[34m";
    pub const CYAN:    &str = "\x1b[36m";
    pub const GREEN:   &str = "\x1b[32m";
    pub const YELLOW:  &str = "\x1b[33m";
    pub const RED:     &str = "\x1b[31m";
    pub const MAGENTA: &str = "\x1b[35m";

    pub fn dir(s: &str, on: bool) -> String {
        if on { format!("{}{}{}{}", BOLD, BLUE, s, RESET) } else { s.to_string() }
    }
    pub fn link(s: &str, on: bool) -> String {
        if on { format!("{}{}{}", CYAN, s, RESET) } else { s.to_string() }
    }
    pub fn exec(s: &str, on: bool) -> String {
        if on { format!("{}{}{}", GREEN, s, RESET) } else { s.to_string() }
    }
    pub fn img(s: &str, on: bool) -> String {
        if on { format!("{}{}{}", MAGENTA, s, RESET) } else { s.to_string() }
    }
    pub fn archive(s: &str, on: bool) -> String {
        if on { format!("{}{}{}", RED, s, RESET) } else { s.to_string() }
    }
    pub fn size_str(s: &str, on: bool) -> String {
        if on { format!("{}{}{}", YELLOW, s, RESET) } else { s.to_string() }
    }
}

// ── Glob-lite matching ──────────────────────────────────────────────────────
fn glob_match(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = name.chars().collect();
    glob_rec(&p, &s, 0, 0)
}

fn glob_rec(p: &[char], s: &[char], pi: usize, si: usize) -> bool {
    if pi == p.len() { return si == s.len(); }
    if p[pi] == '*' {
        // skip consecutive stars
        let mut pi2 = pi + 1;
        while pi2 < p.len() && p[pi2] == '*' { pi2 += 1; }
        for j in si..=s.len() {
            if glob_rec(p, s, pi2, j) { return true; }
        }
        return false;
    }
    if si == s.len() { return false; }
    if p[pi] == '?' || p[pi] == s[si] {
        return glob_rec(p, s, pi + 1, si + 1);
    }
    false
}

// ── Human-readable size ─────────────────────────────────────────────────────
fn human_size(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "K", "M", "G", "T", "P"];
    if bytes == 0 { return "0B".to_string(); }
    let exp = (bytes as f64).log(1024.0).floor() as usize;
    let exp = exp.min(UNITS.len() - 1);
    let val = bytes as f64 / 1024_f64.powi(exp as i32);
    if exp == 0 {
        format!("{bytes}B")
    } else {
        format!("{val:.1}{}", UNITS[exp])
    }
}

// ── Unix permissions string ─────────────────────────────────────────────────
fn perms_string(mode: u32, is_dir: bool, is_link: bool) -> String {
    let kind = if is_link { 'l' } else if is_dir { 'd' } else { '-' };
    let bits = [
        (0o400, 'r'), (0o200, 'w'), (0o100, 'x'),
        (0o040, 'r'), (0o020, 'w'), (0o010, 'x'),
        (0o004, 'r'), (0o002, 'w'), (0o001, 'x'),
    ];
    let mut s = String::with_capacity(10);
    s.push(kind);
    for (mask, ch) in &bits {
        s.push(if mode & mask != 0 { *ch } else { '-' });
    }
    s
}

// ── Gitignore support ───────────────────────────────────────────────────────
#[derive(Default)]
struct GitIgnore {
    patterns: Vec<(String, bool)>, // (pattern, negated)
}

impl GitIgnore {
    fn load(dir: &Path) -> Self {
        let mut gi = GitIgnore::default();
        let path = dir.join(".gitignore");
        if let Ok(content) = fs::read_to_string(&path) {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') { continue; }
                let negated = line.starts_with('!');
                let pat = if negated { &line[1..] } else { line };
                gi.patterns.push((pat.to_string(), negated));
            }
        }
        gi
    }

    fn is_ignored(&self, name: &str) -> bool {
        let mut ignored = false;
        for (pat, negated) in &self.patterns {
            if glob_match(pat, name) || glob_match(&format!("*/{pat}"), name) {
                ignored = !negated;
            }
        }
        ignored
    }
}

// ── Tree state ──────────────────────────────────────────────────────────────
struct Tree<'a> {
    args: &'a cli::Args,
    dir_count: AtomicUsize,
    file_count: AtomicUsize,
    writer: BufWriter<io::Stdout>,
}

const TEE:  &str = "├── ";
const LAST: &str = "└── ";
const PIPE: &str = "│   ";
const BLANK:&str = "    ";

impl<'a> Tree<'a> {
    fn new(args: &'a cli::Args) -> Self {
        Tree {
            args,
            dir_count: AtomicUsize::new(0),
            file_count: AtomicUsize::new(0),
            writer: BufWriter::with_capacity(64 * 1024, io::stdout()),
        }
    }

    fn run(&mut self) {
        let root = PathBuf::from(&self.args.path);
        if self.args.json {
            let node = self.build_json(&root, 0);
            println!("{}", serde_json_lite(&node));
            return;
        }

        let display = root.display().to_string();
        writeln!(self.writer, "{}", color::dir(&display, self.args.colorize)).unwrap();
        self.walk(&root, "", 0, &[]);
        let dirs = self.dir_count.load(Ordering::Relaxed);
        let files = self.file_count.load(Ordering::Relaxed);
        writeln!(self.writer, "\n{dirs} directories, {files} files").unwrap();
        self.writer.flush().unwrap();
    }

    fn walk(&mut self, dir: &Path, prefix: &str, depth: usize, _gitignores: &[GitIgnore]) {
        if let Some(max) = self.args.max_depth {
            if depth >= max { return; }
        }

        let mut gitignores: Vec<GitIgnore> = _gitignores.to_vec(); // inherit parent ignores
        // TODO: push would require extending lifetime; simplify by loading per-dir
        let local_gi = if self.args.git_ignore {
            Some(GitIgnore::load(dir))
        } else {
            None
        };

        let entries = match fs::read_dir(dir) {
            Ok(e) => e,
            Err(err) => {
                writeln!(self.writer, "{prefix}{LAST}[error reading dir: {err}]").unwrap();
                return;
            }
        };

        let mut items: Vec<(PathBuf, fs::Metadata, bool)> = entries
            .filter_map(|e| e.ok())
            .filter_map(|e| {
                let path = e.path();
                let meta = path.symlink_metadata().ok()?;
                let is_link = meta.file_type().is_symlink();
                // get real metadata for dirs
                let real_meta = if is_link {
                    fs::metadata(&path).unwrap_or(meta.clone())
                } else {
                    meta.clone()
                };
                let is_dir = real_meta.is_dir();

                let name = path.file_name()?.to_string_lossy().to_string();

                // hidden
                if !self.args.all && name.starts_with('.') { return None; }

                // dirs only
                if self.args.dirs_only && !is_dir { return None; }

                // gitignore
                if let Some(gi) = &local_gi {
                    if gi.is_ignored(&name) { return None; }
                }

                // pattern include
                if let Some(pat) = &self.args.pattern {
                    if !is_dir && !glob_match(pat, &name) { return None; }
                }

                // pattern exclude
                if let Some(pat) = &self.args.exclude {
                    if glob_match(pat, &name) { return None; }
                }

                Some((path, real_meta, is_link))
            })
            .collect();

        // filelimit
        if let Some(limit) = self.args.filelimit {
            if items.len() > limit {
                writeln!(
                    self.writer,
                    "{prefix}{LAST}[{} entries exceeds filelimit, not opening dir]",
                    items.len()
                ).unwrap();
                return;
            }
        }

        // sort
        if self.args.sort_by_size {
            items.sort_by_key(|(_, m, _)| std::cmp::Reverse(m.len()));
        } else {
            items.sort_by(|(a, _, _), (b, _, _)| {
                a.file_name().cmp(&b.file_name())
            });
        }
        if self.args.reverse {
            items.reverse();
        }

        let total = items.len();
        for (idx, (path, meta, is_link)) in items.iter().enumerate() {
            let is_last = idx + 1 == total;
            let connector = if is_last { LAST } else { TEE };
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let is_dir = meta.is_dir();

            // build prefix parts
            let mut line = String::new();

            // inode
            #[cfg(unix)]
            if self.args.inodes {
                use std::os::unix::fs::MetadataExt;
                line.push_str(&format!("{:8} ", meta.ino()));
            }

            // permissions
            if self.args.show_perms {
                let mode = meta.permissions().mode();
                line.push_str(&perms_string(mode, is_dir, *is_link));
                line.push(' ');
            }

            // size
            if self.args.show_size {
                let sz = human_size(meta.len());
                let sz_colored = color::size_str(&format!("{:>6}", sz), self.args.colorize);
                line.push_str(&sz_colored);
                line.push(' ');
            }

            // date
            if self.args.show_date {
                let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
                let secs = mtime.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
                let dt = format_datetime(secs);
                line.push_str(&format!("[{dt}] "));
            }

            // full path or name
            let display_name = if self.args.full_path {
                path.display().to_string()
            } else {
                name.clone()
            };

            // colorize name
            let colored_name = if *is_link {
                let target = fs::read_link(path)
                    .map(|t| t.display().to_string())
                    .unwrap_or_default();
                format!("{} -> {target}", color::link(&display_name, self.args.colorize))
            } else if is_dir {
                color::dir(&display_name, self.args.colorize)
            } else {
                colorize_file(&display_name, meta, self.args.colorize)
            };

            writeln!(
                self.writer,
                "{prefix}{connector}{line}{colored_name}"
            ).unwrap();

            if is_dir {
                self.dir_count.fetch_add(1, Ordering::Relaxed);
                let new_prefix = format!("{prefix}{}", if is_last { BLANK } else { PIPE });
                self.walk(path, &new_prefix, depth + 1, _gitignores);
            } else {
                self.file_count.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    // JSON output (minimal, no external deps)
    fn build_json(&self, path: &Path, depth: usize) -> JsonNode {
        let name = path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        let meta = fs::metadata(path).ok();
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);

        if is_dir {
            let mut children = Vec::new();
            if let Some(max) = self.args.max_depth {
                if depth >= max {
                    return JsonNode::Dir { name, children };
                }
            }
            if let Ok(entries) = fs::read_dir(path) {
                let mut paths: Vec<PathBuf> = entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| {
                        let n = p.file_name().unwrap_or_default().to_string_lossy();
                        self.args.all || !n.starts_with('.')
                    })
                    .collect();
                paths.sort();
                for child in paths {
                    children.push(self.build_json(&child, depth + 1));
                }
            }
            JsonNode::Dir { name, children }
        } else {
            let size = meta.map(|m| m.len()).unwrap_or(0);
            JsonNode::File { name, size }
        }
    }
}

#[allow(dead_code)]
enum JsonNode {
    Dir  { name: String, children: Vec<JsonNode> },
    File { name: String, size: u64 },
}

fn serde_json_lite(node: &JsonNode) -> String {
    match node {
        JsonNode::File { name, size } =>
            format!(r#"{{"type":"file","name":{n},"size":{size}}}"#, n = json_str(name)),
        JsonNode::Dir { name, children } => {
            let kids: Vec<String> = children.iter().map(serde_json_lite).collect();
            format!(r#"{{"type":"directory","name":{n},"contents":[{c}]}}"#,
                n = json_str(name), c = kids.join(","))
        }
    }
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

// ── File coloring by extension / executable bit ────────────────────────────
fn colorize_file(name: &str, meta: &fs::Metadata, on: bool) -> String {
    if !on { return name.to_string(); }
    let mode = meta.permissions().mode();
    if mode & 0o111 != 0 {
        return color::exec(name, true);
    }
    let ext = Path::new(name).extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "jpg"|"jpeg"|"png"|"gif"|"bmp"|"svg"|"webp"|"ico"|"tiff" => color::img(name, true),
        "zip"|"tar"|"gz"|"bz2"|"xz"|"7z"|"rar"|"zst"|"lz4" => color::archive(name, true),
        _ => name.to_string(),
    }
}

// ── Simple datetime formatter (no chrono dep) ──────────────────────────────
fn format_datetime(secs: u64) -> String {
    // Basic: days since epoch
    let s = secs % 60;
    let m = (secs / 60) % 60;
    let h = (secs / 3600) % 24;
    let days = secs / 86400;
    // Zeller's congruence for month/day/year
    let (y, mo, d) = days_to_ymd(days);
    format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}")
}

fn days_to_ymd(mut days: u64) -> (u64, u64, u64) {
    // Algorithm: civil date from days since 1970-01-01
    let z = days + 719468;
    let era = z / 146097;
    let doe = z % 146097;
    let yoe = (doe - doe/1460 + doe/36524 - doe/146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365*yoe + yoe/4 - yoe/100);
    let mp = (5*doy + 2) / 153;
    let d = doy - (153*mp + 2)/5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

extern crate libc;

fn main() {
    let args = cli::parse();
    let mut tree = Tree::new(&args);
    tree.run();
}

// ── Needed so Reverse works ────────────────────────────────────────────────
use std::cmp::Reverse;
