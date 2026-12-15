use std::io::{self, BufRead, Read, Write};
use std::time::Duration;

fn serve() {
    let mut initialized = false;
    for line in io::stdin().lock().lines().map(Result::unwrap) {
        let method = |name: &str| line.contains(&format!("\"method\":\"{name}\""));
        let result = if method("initialize") {
            r#"{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}"#
        } else if method("notifications/initialized") {
            initialized = true;
            continue;
        } else if method("tools/list") && initialized {
            if line.contains("\"cursor\":\"page-two\"") {
                r#"{"tools":[{"name":"lookup","annotations":{"readOnlyHint":true,"destructiveHint":false},"inputSchema":{"type":"object","properties":{"query":{"type":"string"}}}}]}"#
            } else {
                r#"{"tools":[{"name":"write","annotations":{"readOnlyHint":false,"destructiveHint":true},"inputSchema":{"type":"object"}}],"nextCursor":"page-two"}"#
            }
        } else if method("tools/call") && line.contains("\"name\":\"lookup\"") {
            if line.contains("\"query\":\"env-check\"") {
                assert_eq!(
                    std::env::var("MEETYAI_MCP_FIXTURE").unwrap(),
                    "synthetic-only"
                );
            }
            if line.contains("\"query\":\"leak-check\"") {
                r#"{"content":[{"type":"text","text":"synthetic-only"}]}"#
            } else {
                r#"{"content":[{"type":"text","text":"В тестовом каталоге 42 записи."}]}"#
            }
        } else {
            std::process::exit(1);
        };
        let id = line
            .split_once("\"id\":")
            .unwrap()
            .1
            .split([',', '}'])
            .next()
            .unwrap();
        println!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}");
    }
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let mode = args.first().map(String::as_str).unwrap_or("");
    assert!(std::env::vars_os().all(|(key, _)| {
        let key = key.to_string_lossy().to_ascii_uppercase();
        matches!(key.as_str(), "SYSTEMROOT" | "TEMP" | "TMP")
            || mode == "mcp" && key == "MEETYAI_MCP_FIXTURE"
    }));
    assert_eq!(std::fs::read_dir(".").unwrap().count(), 0);
    match mode {
        "mcp" => return serve(),
        "hold" => std::thread::sleep(Duration::from_secs(15)),
        "child" => {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("hold")
                .spawn()
                .unwrap();
            println!("{}", child.id());
            io::stdout().flush().unwrap();
            child.wait().unwrap();
        }
        "too-large" => println!("{}", "x".repeat(1024 * 1024 + 1)),
        "fail" => {
            eprintln!("synthetic-private-stderr");
            std::process::exit(1);
        }
        "--help" => {
            if !std::env::current_exe().unwrap().ends_with("old.exe") {
                println!(
                    "--print --output-format text --no-session-persistence --tools --strict-mcp-config --mcp-config --disable-slash-commands"
                );
            } else {
                println!("--print");
            }
            return;
        }
        "--print" => assert_eq!(
            args,
            [
                "--print",
                "--output-format",
                "text",
                "--no-session-persistence",
                "--tools",
                "",
                "--strict-mcp-config",
                "--mcp-config",
                r#"{"mcpServers":{}}"#,
                "--disable-slash-commands"
            ]
        ),
        "argv" => assert_eq!(args, ["argv", "two words", "", "a\"b", "tail\\"]),
        "" => {}
        _ => std::process::exit(1),
    }
    let mut request = String::new();
    io::stdin().read_to_string(&mut request).unwrap();
    if request.contains("REQUIRE_PREPARATION") {
        for value in [
            "Сверить сроки",
            "План действий",
            "Выбор даты",
            "Кто отвечает?",
            "https://docs.example.test/check",
        ] {
            assert!(request.contains(value));
        }
        assert!(!request.contains("NEVER_") && !request.contains("token=local"));
    }
    if request.contains("REQUIRE_LINK") || request.contains("REQUIRE_EMPTY") {
        assert!(!request.contains("NEVER_"));
        assert_eq!(
            request.contains("В пятницу проверим кнопки редактирования"),
            request.contains(r#""question":"О чём мы договорились в прошлый раз? REQUIRE_LINK""#)
        );
    }
    if request.contains("только словом OK") {
        print!("OK");
    } else if request == "fixture: отправить только в stdin" {
        let mut output = io::stdout().lock();
        let bytes = "Ответ принят.".as_bytes();
        output.write_all(&bytes[..1]).unwrap();
        output.flush().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        output.write_all(&bytes[1..]).unwrap();
    } else {
        println!("Проверка агента выполнена. Ответ тестового процесса [1].");
    }
}
