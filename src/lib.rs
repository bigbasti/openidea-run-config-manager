//! Run Configuration Manager for OpenIDEA.

use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    host, register_plugin, Context, Error, Event, ExecutionConfigurations, Invocation, LogLevel, Plugin,
    PluginExecutionConfiguration, Project,
};

pub mod adapters;
pub mod caps;
pub mod launch;
pub mod runs;
pub mod model;
pub mod probe;
pub mod proc;
pub mod editor;
pub mod envfile;
pub mod store;
pub mod util;
pub mod vars;
pub mod view;

#[derive(Default)]
pub struct Main;

impl Plugin for Main {
    fn activate(&mut self, ctx: &Context) -> Result<(), Error> {
        caps::set(&ctx.capabilities);
        runs::on_activate();
        if let Err(e) = host::subscribe_paths("files-changed", &[".vscode/run.json"]) {
            host::log(LogLevel::Warn, &format!("subscribe run.json changes: {e}"));
        }
        Ok(())
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        let projects = host::projects().unwrap_or_default();
        let before: Vec<_> = projects.iter().map(run_signature).collect();
        let mut changed_files: Vec<String> = Vec::new();
        for e in events {
            match e {
                Event::Timer(id) if id == editor::SLOW_TIMER => editor::on_timer(),
                Event::FilesChanged(batch) => match batch.project.clone().or_else(|| ctx.project().and_then(|p| p.root().ok())) {
                    Some(root) => changed_files.push(root),
                    None => changed_files.extend(projects.iter().filter_map(|p| p.root().ok())),
                },
                other => runs::on_event(other),
            }
        }
        // `post_view_message` goes to the invocation's window when it has one, else to every window
        // (each page keeps only its own root's tree). With a window, only its project's tree is
        // pushed: another project's tree would land in the wrong window and be dropped there, so
        // that project's window catches up on its own next event, action or `ready`.
        let scope = ctx.project().and_then(|p| p.root().ok());
        for (p, sig) in projects.iter().zip(before) {
            let root = p.root().unwrap_or_default();
            if scope.as_ref().is_some_and(|s| *s != root) {
                continue;
            }
            if changed_files.contains(&root) {
                runs::reload::reload_ide_configs(p);
            }
            if changed_files.contains(&root) || run_signature(p) != sig {
                view::push_tree(p);
            }
        }
    }

    fn run_command(&mut self, command: &str, ctx: &Invocation, _input: Option<&str>) -> Result<Option<String>, Error> {
        view::commands::run_command(command, ctx)
    }
}

/// What of a project's run state the tree shows (the output tail is not part of it).
fn run_signature(project: &Project) -> Vec<(String, runs::RunPhase, Option<i32>)> {
    let root = project.root().unwrap_or_default();
    runs::RunState::load(&root).records.into_iter().map(|r| (r.config_id, r.phase, r.exit_status)).collect()
}

impl Views for Main {
    fn render(&mut self, view: &str, _viewport: Option<Viewport>, _ctx: &Invocation) -> Result<View, Error> {
        if view == editor::DIALOG {
            return Ok(View::message("The configuration editor is shown by the plugin's page."));
        }
        if view != view::VIEW {
            return Err(Error::NotFound(view.into()));
        }
        // The tool window is the plugin's page; nothing is rendered here.
        Ok(View::message("The Run Configurations window is shown by the plugin's page."))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        if view == editor::DIALOG {
            editor::on_view_event(event, ctx);
            return Ok(());
        }
        let ViewEvent::Message(text) = event else { return Ok(()) };
        if view != view::VIEW {
            return Ok(());
        }
        match serde_json::from_str::<serde_json::Value>(&text) {
            Ok(msg) => view::on_tree_message(&msg, ctx),
            Err(_) => {
                host::log(LogLevel::Warn, "ignoring a malformed tree message");
                Ok(())
            }
        }
    }
}

impl ExecutionConfigurations for Main {
    fn execution_configurations(&mut self, project_root: &str) -> Vec<PluginExecutionConfiguration> {
        let project = openidea_plugin::host::projects()
            .ok()
            .and_then(|ps| ps.into_iter().find(|p| p.root().is_ok_and(|r| r == project_root)));
        match project {
            Some(p) => launch::scripts::execution_list(&p),
            None => Vec::new(),
        }
    }
}

register_plugin!(Main, views, execution_configurations);

#[cfg(test)]
mod tests {
    use super::*;
    use openidea_plugin::mock::MockHost;

    #[test]
    fn activate_succeeds() {
        let host = MockHost::install();
        Main::default().activate(&host.context("bigbasti.run-config-manager")).unwrap();
    }
}
