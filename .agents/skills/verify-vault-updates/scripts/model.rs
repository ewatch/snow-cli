use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;

type Entries = BTreeMap<String, Secret>;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Secret(String);

impl Secret {
    fn new(value: String) -> Self {
        Self(value)
    }
}

#[derive(Clone, Copy)]
pub enum CredentialStoreMode {
    File,
}

mod anyhow {
    pub(super) type Result<T> = std::result::Result<T, std::convert::Infallible>;
}

struct FileKey;

struct VaultPayload {
    entries: Entries,
}

include!("vault_updates.rs");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    Lock,
    Load,
    Replace,
    Unlock,
    Return,
}

struct Worker {
    ready: mpsc::Sender<Step>,
    resume: mpsc::Receiver<()>,
    vault: Arc<Mutex<Entries>>,
}

thread_local! {
    static WORKER: RefCell<Option<Worker>> = const { RefCell::new(None) };
}

fn step(event: Step) {
    WORKER.with_borrow(|slot| {
        let worker = slot.as_ref().unwrap();
        worker.ready.send(event).unwrap();
        if event != Step::Return {
            worker.resume.recv().unwrap();
        }
    });
}

struct Lock;

impl Drop for Lock {
    fn drop(&mut self) {
        step(Step::Unlock);
    }
}

fn acquire_vault_lock(_: &Path) -> anyhow::Result<Lock> {
    step(Step::Lock);
    Ok(Lock)
}

fn vault_path_for(dir: &Path) -> PathBuf {
    dir.join("credentials.enc")
}

fn load_or_create_for_write(
    _: CredentialStoreMode,
    dir: &Path,
) -> anyhow::Result<(FileKey, VaultPayload, PathBuf)> {
    step(Step::Load);
    let entries = WORKER.with_borrow(|slot| slot.as_ref().unwrap().vault.lock().unwrap().clone());
    Ok((FileKey, VaultPayload { entries }, vault_path_for(dir)))
}

fn save_payload(_: &FileKey, payload: &VaultPayload, _: &Path) -> anyhow::Result<()> {
    step(Step::Replace);
    WORKER.with_borrow(|slot| {
        *slot.as_ref().unwrap().vault.lock().unwrap() = payload.entries.clone();
    });
    Ok(())
}

#[derive(Clone, Copy)]
enum Update {
    Set(&'static str),
    Delete(&'static str),
}

impl Update {
    fn apply(self, dir: &Path) {
        match self {
            Self::Set(key) => set_entry(CredentialStoreMode::File, dir, key, "new").unwrap(),
            Self::Delete(key) => {
                delete_entries(CredentialStoreMode::File, dir, &[key.into()]).unwrap()
            }
        }
    }

    fn describe(self) -> String {
        match self {
            Self::Set(key) => format!("set_entry({key})"),
            Self::Delete(key) => format!("delete_entries({key})"),
        }
    }
}

struct WorkerControl {
    ready: mpsc::Receiver<Step>,
    resume: mpsc::Sender<()>,
}

fn replay(
    dir: &Path,
    updates: [Update; 2],
    schedule: &[usize],
) -> (Vec<usize>, Entries, Vec<String>) {
    let initial = Entries::from([
        ("keep:password".into(), Secret::new("unchanged".into())),
        ("old:password".into(), Secret::new("old".into())),
    ]);
    let vault = Arc::new(Mutex::new(initial));
    thread::scope(|scope| {
        let workers = updates.map(|update| {
            let (ready_tx, ready) = mpsc::channel();
            let (resume, resume_rx) = mpsc::channel();
            let vault = Arc::clone(&vault);
            scope.spawn(move || {
                WORKER.replace(Some(Worker {
                    ready: ready_tx,
                    resume: resume_rx,
                    vault,
                }));
                update.apply(dir);
                step(Step::Return);
            });
            WorkerControl { ready, resume }
        });
        let mut pending = workers
            .each_ref()
            .map(|worker| worker.ready.recv().unwrap());
        let mut lock_owner = None;
        let mut trace = Vec::new();
        let mut next_choices = Vec::new();

        for index in 0.. {
            let enabled: Vec<_> = (0..2)
                .filter(|&id| match pending[id] {
                    Step::Return => false,
                    Step::Lock => lock_owner.is_none(),
                    _ => true,
                })
                .collect();
            if index == schedule.len() {
                next_choices.clone_from(&enabled);
            }

            // After replaying the prefix, record every possible next choice.
            // Finish this run deterministically so all scoped threads can join.
            let Some(id) = schedule
                .get(index)
                .copied()
                .or_else(|| enabled.first().copied())
            else {
                assert_eq!(pending, [Step::Return; 2], "modeled lock deadlock");
                assert_eq!(lock_owner, None, "modeled lock leaked");
                break;
            };
            assert!(enabled.contains(&id), "invalid schedule prefix");
            match pending[id] {
                Step::Lock => lock_owner = Some(id),
                Step::Unlock => assert_eq!(lock_owner.take(), Some(id)),
                _ => {}
            }
            trace.push(format!("{}: {:?}", updates[id].describe(), pending[id]));
            workers[id].resume.send(()).unwrap();
            pending[id] = workers[id].ready.recv().unwrap();
        }

        (next_choices, vault.lock().unwrap().clone(), trace)
    })
}

fn main() -> std::process::ExitCode {
    let executable = std::env::current_exe().unwrap();
    let dir = executable.parent().unwrap();
    // delete_entries uses Path::exists before taking the lock. The modeled
    // vault starts present and both workers replace it without unlinking it.
    std::fs::File::create_new(vault_path_for(dir)).unwrap();

    for updates in [
        [
            Update::Set("first:password"),
            Update::Set("second:password"),
        ],
        [
            Update::Set("first:password"),
            Update::Delete("old:password"),
        ],
    ] {
        let mut expected = Entries::from([
            ("keep:password".into(), Secret::new("unchanged".into())),
            ("old:password".into(), Secret::new("old".into())),
        ]);
        for update in updates {
            match update {
                Update::Set(key) => {
                    expected.insert(key.into(), Secret::new("new".into()));
                }
                Update::Delete(key) => {
                    expected.remove(key);
                }
            }
        }

        let mut queue = VecDeque::from([Vec::new()]);
        let mut completed = 0;
        while let Some(schedule) = queue.pop_front() {
            let (next_choices, actual, trace) = replay(dir, updates, &schedule);
            if !next_choices.is_empty() {
                for id in next_choices {
                    let mut next = schedule.clone();
                    next.push(id);
                    queue.push_back(next);
                }
                continue;
            }

            completed += 1;
            if actual != expected {
                eprintln!("FAIL: completed vault operations did not preserve both effects");
                for (index, event) in trace.iter().enumerate() {
                    eprintln!("  {}. {event}", index + 1);
                }
                eprintln!("  Expected {expected:?}");
                eprintln!("  Observed {actual:?}");
                return std::process::ExitCode::FAILURE;
            }
        }
        println!(
            "PASS: {} and {} preserve both effects across {completed} schedules",
            updates[0].describe(),
            updates[1].describe()
        );
    }

    std::process::ExitCode::SUCCESS
}
