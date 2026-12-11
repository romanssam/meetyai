use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::process::ExitCode;

use meetyai::knowledge::{Hit, KnowledgeBase, Result, Search, SourceImport};
use serde::Deserialize;

const USAGE: &str = "knowledge seed <db> <workspace> <bundle.json>
knowledge start <db> <workspace> <meeting> [context]
knowledge search <db> <workspace> <meeting> <key|text> <query>";

#[derive(Deserialize)]
struct SourceBundle {
    context_key: String,
    context_name: String,
    sources: Vec<SourceImport>,
}

fn seed(path: &str, workspace: &str, bundle_path: &str) -> Result<()> {
    let bundle: SourceBundle = serde_json::from_reader(BufReader::new(File::open(bundle_path)?))?;
    let mut db = KnowledgeBase::open(path, workspace)?;
    db.seed_context(&bundle.context_key, &bundle.context_name, &bundle.sources)?;
    println!(
        "Контекст «{}» ({}) в области {workspace}. Источников в наборе: {}.",
        bundle.context_name,
        bundle.context_key,
        bundle.sources.len()
    );
    Ok(())
}

fn print_hit(hit: &Hit) {
    let kind = match hit.kind.as_str() {
        "note" => "Моя заметка",
        "text" => "Материал встречи",
        "prepared" => "Повестка",
        _ => "Источник",
    };
    let owner = hit
        .source_key
        .as_deref()
        .or(hit.meeting_key.as_deref())
        .unwrap_or("");
    print!("{kind} {owner} · {} (ID {})", hit.key, hit.id);
    if let Some(revision) = hit.revision {
        print!(" · ревизия {revision}");
    }
    if let Some(date) = &hit.recorded_at {
        print!(" · {date}");
    }
    if let Some(anchor) = &hit.anchor_source {
        print!(" · привязка к {anchor}");
    }
    if let Some(ms) = hit.time_ms {
        print!(
            " · {:02}:{:02}.{:03}",
            ms / 60_000,
            ms / 1_000 % 60,
            ms % 1_000
        );
    }
    println!("\n{}", hit.quote);
    if let Some(link) = &hit.link {
        println!("{link}");
    }
}

fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [cmd, path, workspace, bundle] if cmd == "seed" => seed(path, workspace, bundle),
        [cmd, path, workspace, meeting, rest @ ..] if cmd == "start" && rest.len() <= 1 => {
            let context = rest.first().map(String::as_str);
            let mut db = KnowledgeBase::open(path, workspace)?;
            db.start_meeting(meeting, context)?;
            println!(
                "Создана встреча {meeting} в области {workspace} · {}",
                context.unwrap_or("Автопоиск")
            );
            Ok(())
        }
        [cmd, path, workspace, meeting, mode, terms @ ..]
            if cmd == "search" && !terms.is_empty() =>
        {
            if !Path::new(path).is_file() {
                return Err(format!("Файл базы не найден: {path}").into());
            }
            let query = terms.join(" ");
            let search = match mode.as_str() {
                "key" => Search::Exact(&query),
                "text" => Search::Text(&query),
                _ => return Err(USAGE.into()),
            };
            let db = KnowledgeBase::open(path, workspace)?;
            let hits = db.search(meeting, search)?;
            println!("Найдено: {}", hits.len());
            for hit in &hits {
                print_hit(hit);
            }
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
