use super::*;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const MODE: &str = "JAINE_PROCESS_TREE_TEST";

fn envs(command: &Command) -> std::collections::BTreeMap<String, Option<String>> {
    command
        .as_std()
        .get_envs()
        .map(|(name, value)| {
            (
                name.to_string_lossy().to_ascii_uppercase(),
                value.map(|value| value.to_string_lossy().into_owned()),
            )
        })
        .collect()
}

fn system_root() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())
}

#[test]
fn the_profiles_set_what_the_table_says() {
    let root = system_root();
    let path = format!(r"{root}\System32;{root};{root}\System32\Wbem");

    let mut command = Command::new("x");
    apply_base_env(&mut command, EnvProfile::Modelm8);
    let env = envs(&command);
    assert_eq!(env["PATH"].as_deref(), Some(path.as_str()));
    assert_eq!(env["SYSTEMROOT"].as_deref(), Some(root.as_str()));
    assert_eq!(env["NODE_ENV"].as_deref(), Some("production"));
    assert!(!env.contains_key("USERPROFILE") && !env.contains_key("TEMP"));

    let mut command = Command::new("x");
    apply_base_env(&mut command, EnvProfile::Diagnostics);
    let env = envs(&command);
    assert_eq!(env["MODELM8_ENV"].as_deref(), Some("production"));
    assert_eq!(env["NODE_ENV"].as_deref(), Some("production"));

    let dir = Path::new(r"C:\state\run");
    let mut command = Command::new("x");
    apply_base_env(
        &mut command,
        EnvProfile::CopilotRuntime {
            dir,
            interactive: None,
        },
    );
    let env = envs(&command);
    assert_eq!(env["PATH"].as_deref(), Some(path.as_str()));
    assert_eq!(env["USERPROFILE"].as_deref(), Some(r"C:\state\run"));
    assert_eq!(env["COPILOT_HOME"].as_deref(), Some(r"C:\state\run"));
    assert_eq!(env["LOCALAPPDATA"].as_deref(), Some(r"C:\state\run\cache"));
    assert_eq!(env["TEMP"].as_deref(), Some(r"C:\state\run"));
    assert_eq!(env["TMP"].as_deref(), Some(r"C:\state\run"));
    assert!(!env.contains_key("HOMEPATH"));

    let mut command = Command::new("x");
    apply_base_env(
        &mut command,
        EnvProfile::CopilotRuntime {
            dir,
            interactive: Some((Path::new(r"C:\Users\u"), Path::new(r"C:\state"))),
        },
    );
    let env = envs(&command);
    assert_eq!(env["USERPROFILE"].as_deref(), Some(r"C:\Users\u"));
    assert_eq!(env["COPILOT_HOME"].as_deref(), Some(r"C:\state"));
    assert_eq!(env["TEMP"].as_deref(), Some(r"C:\state\run"));

    let mut command = Command::new("x");
    apply_base_env(
        &mut command,
        EnvProfile::CopilotLogin {
            home: Path::new(r"C:\Users\u"),
            state: Path::new(r"C:\state"),
        },
    );
    let env = envs(&command);
    assert_eq!(env["USERPROFILE"].as_deref(), Some(r"C:\Users\u"));
    assert_eq!(env["COPILOT_HOME"].as_deref(), Some(r"C:\state"));
    assert_eq!(env["COPILOT_TELEMETRY_DISABLED"].as_deref(), Some("true"));
}

#[test]
fn is_alive_finds_this_process_and_not_a_missing_one() {
    assert!(is_alive(std::process::id()));
    assert!(!is_alive(4_000_000_000));
}

#[test]
fn an_empty_tree_does_nothing() {
    let mut tree = ProcessTree::empty();
    assert_eq!(tree.pid(), None);
    assert!(tree.terminate().is_ok());
}

/// Not a test by itself: the test below starts this test binary again with `MODE` set, and
/// the binary then plays the child ("parent") or the grandchild ("leaf").
#[test]
#[allow(clippy::zombie_processes)] // the grandchild is meant to be left behind
fn tree_helper() {
    match std::env::var(MODE).as_deref() {
        Ok("parent") => {
            // Wait for "go" so that the test has attached the job before a grandchild exists.
            let mut line = String::new();
            std::io::stdin().read_line(&mut line).unwrap();
            let leaf = std::process::Command::new(std::env::current_exe().unwrap())
                .args(helper_args())
                .env(MODE, "leaf")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            println!("LEAF_PID={}", leaf.id());
            std::thread::sleep(std::time::Duration::from_secs(120));
        }
        Ok("leaf") => std::thread::sleep(std::time::Duration::from_secs(120)),
        _ => {}
    }
}

fn helper_args() -> Vec<String> {
    let name = module_path!().split_once("::").unwrap().1;
    vec![
        format!("{name}::tree_helper"),
        "--exact".into(),
        "--nocapture".into(),
        "--test-threads=1".into(),
    ]
}

async fn wait_until_gone(pid: u32) -> bool {
    for _ in 0..100 {
        if !is_alive(pid) {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    false
}

#[tokio::test]
async fn terminate_ends_the_child_and_its_grandchild() {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(helper_args())
        .env(MODE, "parent")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    ProcessTree::prepare(&mut command);
    let mut child = command.spawn().unwrap();
    let mut tree = ProcessTree::attach(&child).unwrap();
    assert_eq!(tree.pid(), child.id());
    let parent = tree.pid().unwrap();

    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(b"go\n").await.unwrap();
    stdin.flush().await.unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut seen = Vec::new();
    let leaf: u32 = loop {
        let next = tokio::time::timeout(std::time::Duration::from_secs(30), lines.next_line())
            .await
            .unwrap_or_else(|_| {
                panic!(
                    "the helper reports its child; output so far: {seen:?}, exit: {:?}",
                    child.try_wait()
                )
            });
        let line = next
            .unwrap()
            .unwrap_or_else(|| panic!("the helper ended before it reported: {seen:?}"));
        if let Some((_, pid)) = line.split_once("LEAF_PID=") {
            break pid.trim().parse().unwrap();
        }
        seen.push(line);
    };
    assert!(is_alive(parent) && is_alive(leaf));

    tree.terminate().unwrap();
    assert_eq!(tree.pid(), None);
    tree.terminate().unwrap();
    child.wait().await.unwrap();
    drop(stdin);
    assert!(wait_until_gone(parent).await, "the child is gone");
    assert!(wait_until_gone(leaf).await, "the grandchild is gone");
}
