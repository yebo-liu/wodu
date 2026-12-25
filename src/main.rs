use anyhow::Result;
use clap::{Parser, Subcommand};
use std::io::IsTerminal;
use std::path::PathBuf;

use wodu::{ColorDepth, ExportFormat};

use document::view::{view, with_notes, ViewMode};

mod ansi;
mod claude;
mod color;
mod config;
mod document;
mod export;
mod finder;
mod highlights;
pub mod image_extractor;
mod keymap;
mod layout;
mod maths;
mod mermaid;
mod piped;
mod reader;
mod state;
pub mod terminal_image;
mod theme;
mod ui;
mod vector;
mod vim;
mod widgets;
mod zotero;

#[derive(Parser)]
#[command(
    name = "wodu",
    version,
    about = "Terminal reader for Word documents and Markdown",
    long_about = "Read Word documents and Markdown in the terminal: each file in a tab, or `wodu` alone \
                  (or `wodu FOLDER`) to find one by name",
    // `wodu config get …`: the command wins over a file called "get".
    subcommand_precedence_over_arg = true
)]
struct Cli {
    /// Documents to open, each in a tab (.docx, .doc, .md, .txt), a folder to find one in,
    /// or - to read one from a pipe
    #[arg(value_name = "FILE")]
    files: Vec<PathBuf>,

    /// What to call the document read from a pipe
    #[arg(long, value_name = "TITLE", default_value = "piped")]
    name: String,

    /// Open the tabs that were open when wodu last ended
    #[arg(long, conflicts_with_all = ["files", "export"])]
    last: bool,

    /// Start with the outline open
    #[arg(short, long, global = true)]
    outline: bool,

    /// Jump to specific page
    #[arg(short, long, global = true)]
    page: Option<usize>,

    /// Search and highlight term
    #[arg(short, long, global = true)]
    search: Option<String>,

    /// Export format
    #[arg(long, value_enum, global = true)]
    export: Option<ExportFormat>,

    /// Terminal width for ANSI export (default: $COLUMNS or 80)
    #[arg(short = 'w', long, value_name = "COLS")]
    terminal_width: Option<usize>,

    /// Color depth for ANSI export
    #[arg(long, value_enum, default_value = "auto")]
    color_depth: ColorDepth,

    /// Force interactive UI mode (bypass TTY detection)
    #[arg(long)]
    force_ui: bool,

    /// Enable color support for text rendering
    #[arg(long)]
    color: bool,

    /// Restore last saved scroll position for this document
    #[arg(short = 'r', long)]
    restore_position: bool,

    /// Display images inline in terminal (auto-detect capabilities)
    #[arg(long)]
    images: bool,

    /// Force text-only mode for images (no inline display)
    #[arg(long)]
    no_images: bool,

    /// Extract images to a directory
    #[arg(long)]
    extract_images: Option<PathBuf>,

    /// Maximum image width in terminal columns (default: auto-detect)
    #[arg(long, value_name = "COLS")]
    image_width: Option<u32>,

    /// Maximum image height in terminal rows (default: auto-detect)  
    #[arg(long, value_name = "ROWS")]
    image_height: Option<u32>,

    /// Image scaling factor (0.1 to 2.0, default: 1.0)
    #[arg(long, value_name = "SCALE")]
    image_scale: Option<f32>,

    /// Test terminal image capabilities
    #[arg(long)]
    debug_terminal: bool,

    /// The heading to open at, for documents wodu makes itself
    #[arg(skip)]
    place: Option<String>,

    #[command(subcommand)]
    command: Option<Commands>,
}

impl Cli {
    fn image_options(&self) -> document::ImageOptions {
        document::ImageOptions {
            enabled: self.images,
            max_width: self.image_width,
            max_height: self.image_height,
            scale: self.image_scale,
        }
    }
}

#[derive(Subcommand)]
enum Commands {
    /// Read a conversation with Claude Code: the last one in this folder, or the one named
    Claude {
        /// Words of its title, the start of its id, or a .jsonl file
        #[arg(value_name = "WHICH")]
        which: Vec<String>,
        /// The conversation of the Claude Code with this process number
        #[arg(long, conflicts_with = "which")]
        pid: Option<u32>,
        /// Choose from all conversations, this folder's first (printed when not in a terminal)
        #[arg(long, conflicts_with_all = ["which", "pid"])]
        list: bool,
    },
    /// Set configuration value
    Set { key: String, value: String },
    /// Get configuration value
    Get { key: String },
    /// Initialize configuration
    Init,
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut cli = Cli::parse();

    // Handle debug terminal command
    if cli.debug_terminal {
        use terminal_image::TerminalImageRenderer;
        let renderer = TerminalImageRenderer::new();
        renderer.print_capabilities();
        return Ok(());
    }

    match &cli.command {
        Some(Commands::Init) => {
            let cfg = config::Config::default();
            cfg.save()?;
            println!(
                "Configuration initialized at: {}",
                config::Config::config_file_path()?.display()
            );
            println!("Edit that file to customize keybindings. Valid presets: default, vim, less");
            return Ok(());
        }
        Some(Commands::Set { key, value }) => {
            let mut cfg = config::Config::load()?;
            cfg.set_value(key, value)?;
            cfg.save()?;
            println!("{key} = {value}");
            return Ok(());
        }
        Some(Commands::Get { key }) => {
            let cfg = config::Config::load()?;
            match cfg.get_value(key) {
                Some(v) => println!("{v}"),
                None => anyhow::bail!("Unknown config key: {key}"),
            }
            return Ok(());
        }
        // In a terminal the list is there to choose from.
        Some(Commands::Claude { list: true, .. }) if !std::io::stdout().is_terminal() => {
            return claude::list()
        }
        Some(Commands::Claude { .. }) | None => {}
    }

    let cfg = config::Config::load()?;

    if let Some(Commands::Claude { list: true, .. }) = &cli.command {
        cli.images = !cli.no_images && (cli.images || cfg.display.images);
        let result = ui::run_viewer(ui::Opening::Conversations, &cli, &cfg).await;
        image_extractor::remove_run_dir();
        return result;
    }
    if let Some(Commands::Claude { which, pid, .. }) = &cli.command {
        let conversation = claude::Conversation::open(&which.join(" "), *pid)?;
        cli.files = vec![conversation.document().to_path_buf()];
        if cli.search.is_none() && cli.page.is_none() {
            cli.place = conversation.newest();
        }
        if cli.export.is_none() {
            conversation.follow();
        }
        let result = open(cli, cfg).await;
        image_extractor::remove_run_dir();
        return result;
    }

    if let Some(dash) = cli.files.iter().position(|f| f.as_os_str() == "-") {
        cli.files[dash] = piped::read(&cli.name)?;
        if cli.export.is_none() && cli.extract_images.is_none() {
            piped::keys_from_terminal()?;
        }
        let result = open(cli, cfg).await;
        image_extractor::remove_run_dir();
        return result;
    }
    open(cli, cfg).await
}

/// Show what the command line names, or export it.
async fn open(mut cli: Cli, cfg: config::Config) -> Result<()> {
    if cli.last {
        cli.images = !cli.no_images && (cli.images || cfg.display.images);
        let result = ui::run_viewer(ui::Opening::LastTabs, &cli, &cfg).await;
        image_extractor::remove_run_dir();
        return result;
    }
    // `wodu` alone and `wodu folder` open the file finder.
    let folder = match &cli.files[..] {
        [] => Some(None),
        [path] if path.is_dir() => Some(Some(path.clone())),
        _ => None,
    };
    if let Some(folder) = folder {
        if cli.export.is_some() || cli.extract_images.is_some() {
            anyhow::bail!("Please provide a document file");
        }
        cli.images = !cli.no_images && (cli.images || cfg.display.images);
        let result = ui::run_viewer(ui::Opening::Finder(folder), &cli, &cfg).await;
        image_extractor::remove_run_dir();
        return result;
    }
    if cli.files.len() > 1 {
        if cli.export.is_some() {
            anyhow::bail!("--export takes one file");
        }
        if cli.extract_images.is_some() {
            anyhow::bail!("--extract-images takes one file");
        }
    }

    // Figures: --images, or [display] images = true in config (viewer only, so
    // exports stay unchanged); --no-images wins over both.
    cli.images = !cli.no_images && (cli.images || (cfg.display.images && cli.export.is_none()));

    // The first document that can be read; the viewer loads those after it.
    let mut rest = cli.files.clone().into_iter();
    let mut failed = Vec::new();
    let (file_path, document) = loop {
        let Some(path) = rest.next() else {
            anyhow::bail!("{}", failed.join("\n"));
        };
        match load(&path, cli.image_options()).await {
            Ok(document) => break (path, document),
            Err(e) if cli.files.len() == 1 => return Err(e),
            Err(e) => failed.push(format!("{}: {e}", path.display())),
        }
    };
    if cli.export.is_some() {
        if let Some(note) = document::convert::notice(&file_path) {
            eprintln!("wodu: {note}");
        }
    }

    // Handle image extraction flag
    if let Some(extract_dir) = &cli.extract_images {
        use image_extractor::ImageExtractor;

        let mut extractor = ImageExtractor::new()?;
        // A .doc goes through a temporary .docx, as for reading.
        let converted = match document::convert::format(&file_path)? {
            document::convert::Format::Legacy => Some(document::convert::to_docx(&file_path)?),
            document::convert::Format::Docx => None,
        };
        let docx_path = converted
            .as_ref()
            .map_or(file_path.as_path(), |c| c.path.as_path());
        extractor.extract_images_from_docx(docx_path)?;

        // Copy extracted images to the specified directory
        std::fs::create_dir_all(extract_dir)?;
        for (rel_id, temp_path) in extractor.list_images() {
            let target_path = extract_dir.join(rel_id);
            std::fs::copy(temp_path, &target_path)?;
            println!("Extracted: {}", target_path.display());
        }

        println!(
            "Successfully extracted {} images to {}",
            extractor.list_images().len(),
            extract_dir.display()
        );
        return Ok(());
    }

    // Readers get the final text (tracked deletions dropped) with the notes
    // as sections; JSON keeps everything the model holds, and markdown writes
    // notes as its own footnotes.
    if let Some(export_format) = &cli.export {
        match export_format {
            ExportFormat::Ansi => {
                export::export_to_ansi_with_cli_options(
                    &with_notes(view(&document, ViewMode::Final)),
                    cli.terminal_width,
                    &cli.color_depth,
                )?;
            }
            ExportFormat::Json => {
                export::export_document(&document, export_format)?;
            }
            // A Markdown file is its own best Markdown.
            ExportFormat::Markdown if document::formats::is_markdown(&file_path) => {
                use std::io::Write;
                std::io::stdout().write_all(&std::fs::read(&file_path)?)?;
            }
            ExportFormat::Markdown => {
                export::export_document(&view(&document, ViewMode::Final), export_format)?;
            }
            ExportFormat::Text | ExportFormat::Csv => {
                export::export_document(
                    &with_notes(view(&document, ViewMode::Final)),
                    export_format,
                )?;
            }
        }
        return Ok(());
    }

    // Start terminal UI; the figures extracted for it are only needed while it runs
    // The viewer reads tracked changes through its review mode.
    let opening = ui::Opening::Documents {
        first: Box::new(document),
        rest: rest.collect(),
        failed,
    };
    let result = ui::run_viewer(opening, &cli, &cfg).await;
    image_extractor::remove_run_dir();
    result?;

    Ok(())
}

/// Load `path` on a blocking thread (parsing is CPU-intensive).
async fn load(
    path: &std::path::Path,
    options: document::ImageOptions,
) -> Result<document::Document> {
    if !path.exists() {
        anyhow::bail!("File not found: {}", path.display());
    }
    if path.is_dir() {
        anyhow::bail!(
            "{} is a folder; open it alone to choose a file",
            path.display()
        );
    }
    let path = path.to_path_buf();
    tokio::task::spawn_blocking(move || document::load_document(&path, options)).await?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_commands_are_not_files() {
        for args in [
            &["wodu", "config", "get", "keymap.preset"][..],
            &["wodu", "get", "keymap.preset"],
        ] {
            let cli = Cli::parse_from(args);
            assert!(matches!(cli.command, Some(Commands::Get { .. })));
        }
        let cli = Cli::parse_from(["wodu", "a.docx", "b c.docx"]);
        assert!(cli.command.is_none());
        assert_eq!(cli.files.len(), 2);
    }
}
