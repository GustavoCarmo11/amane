use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::data_dirs;

const ICON_EXTENSIONS: [&str; 3] = ["svg", "png", "xpm"];

pub fn read_icon_folders() -> Vec<Vec<PathBuf>> {
    let data_dirs = data_dirs::find();
    let roots: Vec<PathBuf> = data_dirs.iter().map(|dir| dir.join("icons")).collect();

    // Prioridade: QS_ICON_THEME, GSettings/dconf e GTK.
    let mut themes = match user_theme() {
        Some(theme) => inherited(&theme, &roots),
        None => Vec::new(),
    };

    if !themes.iter().any(|theme| theme == "hicolor") {
        themes.push(String::from("hicolor"));
    }

    let mut icon_folders = Vec::new();

    // 1. Ícones originais fornecidos pelos aplicativos.
    icon_folders.extend(theme_icon_folders("hicolor", &roots));

    // 2. Ícones tradicionais fora de temas.
    for dir in &data_dirs {
        let pixmaps = dir.join("pixmaps");

        if pixmaps.is_dir() {
            icon_folders.push(vec![pixmaps]);
        }
    }

    // 3. Tema selecionado e temas herdados como fallback.
    for theme in themes.iter().filter(|theme| theme.as_str() != "hicolor") {
        icon_folders.extend(theme_icon_folders(theme, &roots));
    }

    icon_folders
}

/*
 * Percorre o tema e os temas herdados, começando pelo mais próximo.
 */
fn inherited(theme: &str, roots: &[PathBuf]) -> Vec<String> {
    let mut themes = vec![String::from(theme)];
    let mut next = 0;

    while next < themes.len() {
        let current = themes[next].clone();
        next += 1;

        for parent in parents(&current, roots) {
            if !themes.contains(&parent) {
                themes.push(parent);
            }
        }
    }

    themes
}

fn parents(theme: &str, roots: &[PathBuf]) -> Vec<String> {
    for root in roots {
        let Ok(index) = fs::read_to_string(root.join(theme).join("index.theme")) else {
            continue;
        };

        let mut in_icon_theme = false;

        for line in index.lines() {
            let line = line.trim();

            if line.starts_with('[') {
                in_icon_theme = line == "[Icon Theme]";
                continue;
            }

            if !in_icon_theme {
                continue;
            }

            let Some((key, value)) = line.split_once('=') else {
                continue;
            };

            if key.trim() == "Inherits" {
                return value
                    .split(',')
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                    .map(String::from)
                    .collect();
            }
        }

        return Vec::new();
    }

    Vec::new()
}

// SVG permanece nítido em qualquer tamanho.
fn score(path: &Path) -> u32 {
    let is_svg = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));

    if !is_svg {
        return 1 + size(path);
    }

    let size = match size(path) {
        0 => 512,
        size => size,
    };

    10_000 + size
}

// Extrai o tamanho do diretório, como 48x48/apps.
fn size(path: &Path) -> u32 {
    for part in path.components() {
        let Some(part) = part.as_os_str().to_str() else {
            continue;
        };

        let Some((width, _)) = part.split_once('x') else {
            continue;
        };

        if let Ok(width) = width.parse() {
            return width;
        }
    }

    0
}

fn user_theme() -> Option<String> {
    explicit_quickshell_theme()
        .or_else(gtk3_theme)
        .or_else(gsettings_theme)
        .or_else(dconf_theme)
}

fn explicit_quickshell_theme() -> Option<String> {
    env::var("QS_ICON_THEME")
        .ok()
        .map(|theme| theme.trim().to_string())
        .filter(|theme| !theme.is_empty())
}

fn gsettings_theme() -> Option<String> {
    let output = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    parse_quoted_theme(&String::from_utf8(output.stdout).ok()?)
}

fn dconf_theme() -> Option<String> {
    let output = Command::new("dconf")
        .args(["read", "/org/gnome/desktop/interface/icon-theme"])
        .stderr(Stdio::null())
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    parse_quoted_theme(&String::from_utf8(output.stdout).ok()?)
}

fn parse_quoted_theme(value: &str) -> Option<String> {
    let theme = value
        .trim()
        .trim_matches(|character| character == '\'' || character == '"')
        .trim();

    (!theme.is_empty()).then(|| theme.to_string())
}

fn gtk3_theme() -> Option<String> {
    let config = match env::var("XDG_CONFIG_HOME") {
        Ok(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(env::var("HOME").ok()?).join(".config"),
    };

    let settings = fs::read_to_string(config.join("gtk-3.0/settings.ini")).ok()?;

    let mut in_settings = false;

    for line in settings.lines() {
        let line = line.trim();

        if line.starts_with('[') {
            in_settings = line == "[Settings]";
            continue;
        }

        if !in_settings {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };

        if key.trim() == "gtk-icon-theme-name" {
            let theme = value.trim();

            if !theme.is_empty() {
                return Some(theme.to_string());
            }
        }
    }

    None
}

fn parse_icon_folder_names(index_theme: &str) -> Vec<&str> {
    let mut icon_folder_names = Vec::new();
    let mut in_icon_theme = false;

    for line in index_theme.lines() {
        let line = line.trim();

        if line.starts_with('[') {
            in_icon_theme = line == "[Icon Theme]";
            continue;
        }

        if !in_icon_theme {
            continue;
        }

        let Some((key, value)) = line.split_once('=') else {
            continue;
        };

        if !matches!(key.trim(), "Directories" | "ScaledDirectories") {
            continue;
        }

        for name in value
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            if !icon_folder_names.contains(&name) {
                icon_folder_names.push(name);
            }
        }
    }

    icon_folder_names
}

// A theme can span several roots and only needs one index.theme.
fn theme_icon_folders(theme: &str, roots: &[PathBuf]) -> Vec<Vec<PathBuf>> {
    let Some(index) = roots
        .iter()
        .find_map(|root| fs::read_to_string(root.join(theme).join("index.theme")).ok())
    else {
        return Vec::new();
    };
    let folders = parse_icon_folder_names(&index);
    roots
        .iter()
        .map(|root| {
            let base = root.join(theme);
            folders
                .iter()
                .map(|folder| base.join(folder))
                .filter(|path| path.is_dir())
                .collect::<Vec<_>>()
        })
        .filter(|folders| !folders.is_empty())
        .collect()
}

fn look_up_icon_file_in_folder(icon_name: &str, icon_folder: &Path) -> Option<PathBuf> {
    // Alguns arquivos .desktop incluem a extensão.
    // A desktop icon ID can contain dots without a file extension.
    if Path::new(icon_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| ICON_EXTENSIONS.contains(&extension))
    {
        let icon_file = icon_folder.join(icon_name);
        return icon_file.is_file().then_some(icon_file);
    }

    for extension in ICON_EXTENSIONS {
        let icon_file = icon_folder.join(format!("{icon_name}.{extension}"));

        if icon_file.is_file() {
            return Some(icon_file);
        }
    }

    None
}

fn look_up_icon_file_in_theme(icon_name: &str, theme_icon_folders: &[PathBuf]) -> Option<PathBuf> {
    let mut best_icon_file: Option<PathBuf> = None;

    for icon_folder in theme_icon_folders {
        let Some(icon_file) = look_up_icon_file_in_folder(icon_name, icon_folder) else {
            continue;
        };

        let is_better = match &best_icon_file {
            Some(best) => score(&icon_file) > score(best),
            None => true,
        };

        if is_better {
            best_icon_file = Some(icon_file);
        }
    }

    best_icon_file
}

/*
 * O campo Icon= do .desktop pode conter:
 *
 * 1. Um caminho absoluto para uma imagem.
 * 2. Um nome simbólico que precisa ser resolvido no tema.
 */
pub fn look_up_icon_file(icon_name: &str, icon_folders: &[Vec<PathBuf>]) -> Option<PathBuf> {
    let icon_name = icon_name.trim();

    if icon_name.is_empty() {
        return None;
    }

    // Primeiro, tenta o caminho absoluto declarado no .desktop.
    let direct_path = Path::new(icon_name);

    if direct_path.is_absolute() {
        return direct_path.is_file().then(|| direct_path.to_path_buf());
    }

    // Depois, procura nas pastas na ordem de prioridade.
    for theme_icon_folders in icon_folders {
        if let Some(icon_file) = look_up_icon_file_in_theme(icon_name, theme_icon_folders) {
            return Some(icon_file);
        }
    }

    None
}
