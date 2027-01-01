#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
mod frame_rate;

use skill_library::Library;
use skill_registry::RegistryClient;
use skill_types::{
    AgentFolder, InstallReport, InstalledDetail, InstalledSkill, Result, Risk, SearchResults,
    Settings, SkillDetail, SkillError, SkillRef, SkillSummary,
};
use tauri::{Manager, State, ipc::Channel};

/// Disk work blocks, so it runs off the async threads. The lock keeps two
/// installs from racing for the same folder.
type SharedLibrary = std::sync::Arc<std::sync::Mutex<Library>>;

async fn on_disk<T: Send + 'static>(
    library: &SharedLibrary,
    work: impl FnOnce(&Library) -> Result<T> + Send + 'static,
) -> Result<T> {
    let library = library.clone();
    tauri::async_runtime::spawn_blocking(move || {
        work(
            &library
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    })
    .await
    .map_err(|error| SkillError::Other(error.to_string()))?
}

#[tauri::command]
async fn search(
    client: State<'_, RegistryClient>,
    query: String,
    early: Channel<SearchResults>,
) -> Result<SearchResults> {
    // A closed window is the only way sending fails, and then nobody is waiting.
    let show = |found| _ = early.send(found);
    Ok(client.search(&query, show).await)
}

#[tauri::command]
async fn popular(client: State<'_, RegistryClient>, page: u32) -> Result<Vec<SkillSummary>> {
    client.popular(page).await
}

#[tauri::command]
async fn describe(client: State<'_, RegistryClient>, skill: SkillRef) -> Result<Option<String>> {
    client.describe(&skill).await
}

#[tauri::command]
async fn detail(client: State<'_, RegistryClient>, skill: SkillRef) -> Result<SkillDetail> {
    client.detail(&skill).await
}

#[tauri::command]
async fn install(
    client: State<'_, RegistryClient>,
    library: State<'_, SharedLibrary>,
    skill: SkillRef,
    replace: bool,
    accept_risk: bool,
) -> Result<InstallReport> {
    let (package, ratings) = client.fetch_rated(&skill).await?;
    if !accept_risk {
        let audits = ratings
            .map_err(|_| SkillError::Risky("Could not check whether this skill is safe.".into()))?
            .audits;
        if let Some(audit) = audits.iter().find(|audit| audit.risk == Risk::Unknown) {
            return Err(SkillError::Risky(format!(
                "Could not read the safety rating by {}.",
                audit.provider
            )));
        }
        if let Some(audit) = audits.iter().find(|audit| audit.risk == Risk::Critical) {
            return Err(SkillError::Risky(format!(
                "{} rates this skill as a critical risk.",
                audit.provider
            )));
        }
    }
    on_disk(&library, move |library| {
        let skill = library.install(&skill, &package, replace)?;
        Ok(InstallReport {
            skill,
            complete: package.complete,
        })
    })
    .await
}

#[tauri::command]
async fn list_installed(library: State<'_, SharedLibrary>) -> Result<Vec<InstalledSkill>> {
    on_disk(&library, |library| library.list()).await
}

#[tauri::command]
async fn read_installed(library: State<'_, SharedLibrary>, id: String) -> Result<InstalledDetail> {
    on_disk(&library, move |library| library.read(&id)).await
}

#[tauri::command]
async fn remove_installed(library: State<'_, SharedLibrary>, id: String) -> Result<()> {
    on_disk(&library, move |library| library.remove(&id)).await
}

#[tauri::command]
async fn folders(library: State<'_, SharedLibrary>) -> Result<Vec<AgentFolder>> {
    on_disk(&library, |library| Ok(library.folders())).await
}

#[tauri::command]
async fn get_settings(library: State<'_, SharedLibrary>) -> Result<Settings> {
    on_disk(&library, |library| Ok(library.settings())).await
}

#[tauri::command]
async fn save_settings(library: State<'_, SharedLibrary>, settings: Settings) -> Result<()> {
    on_disk(&library, move |library| library.save_settings(&settings)).await
}

fn main() {
    let context = tauri::generate_context!();
    if std::env::args_os().nth(1).is_some_and(|arg| arg == "mcp") {
        if let Err(err) = skill_mcp::serve(&context.config().identifier) {
            eprintln!("{err}");
            std::process::exit(1);
        }
        return;
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let library = Library::new(app.path().home_dir()?, app.path().app_data_dir()?);
            app.manage(SharedLibrary::new(library.into()));
            app.manage(RegistryClient::new());
            #[cfg(target_os = "linux")]
            for window in app.webview_windows().values() {
                window.with_webview(|view| frame_rate::follow_screen(&view.inner()))?;
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            search,
            popular,
            describe,
            detail,
            install,
            list_installed,
            read_installed,
            remove_installed,
            folders,
            get_settings,
            save_settings,
        ])
        .run(context)
        .expect("the app could not start");
}
