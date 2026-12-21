//! Run Configuration Manager for OpenIDEA.

use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    host, register_plugin, Context, Error, Event, ExecutionConfigurations, Invocation, LogLevel, Plugin,
    PluginExecutionConfiguration,
};

pub mod adapters;
pub mod build_actions;
pub mod caps;
pub mod launch;
pub mod runs;
pub mod scanner;
pub mod model;
pub mod httpview;
pub mod monitor;
pub mod native;
pub mod netmon;
pub mod ports;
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
        monitor::on_activate();
        netmon::on_activate();
        if let Err(e) = host::subscribe_paths("files-changed", &[".vscode/run.json", native::FILES[0], native::FILES[1]]) {
            host::log(LogLevel::Warn, &format!("subscribe run.json changes: {e}"));
        }
        Ok(())
    }

    fn handle_events(&mut self, events: &[Event], ctx: &Invocation) {
        // Which project's run state the events save is tracked as they are handled: a batch of
        // output chunks that changes nothing reads no project list and pushes nothing.
        let _ = runs::state::take_saved();
        let mut changed_files: Vec<String> = Vec::new();
        let mut native_changed: Vec<String> = Vec::new();
        let mut all_changed = false;
        for e in events {
            match e {
                Event::Timer(id) if id == editor::SLOW_TIMER => editor::on_timer(),
                Event::Timer(id) if id == monitor::POLL_TIMER => monitor::on_timer(),
                Event::Timer(id) if id == netmon::POLL_TIMER => netmon::on_timer(),
                Event::FilesChanged(batch) => {
                    // Only run.json feeds the IDE's list of this plugin's configurations; OpenIDEA's
                    // own run.toml files change just the tree.
                    let paths = batch.created.iter().chain(&batch.modified).chain(&batch.removed);
                    let plugin_file = paths.clone().any(|p| p.replace('\\', "/").ends_with(".vscode/run.json"));
                    let only_native = !plugin_file && paths.clone().next().is_some();
                    match batch.project.clone().or_else(|| ctx.project().and_then(|p| p.root().ok())) {
                        Some(root) if only_native => native_changed.push(root),
                        Some(root) => changed_files.push(root),
                        None => all_changed = true,
                    }
                }
                other => runs::on_event(other),
            }
        }
        let saved = runs::state::take_saved();
        if saved.is_empty() && changed_files.is_empty() && native_changed.is_empty() && !all_changed {
            return;
        }
        // `post_view_message` goes to the invocation's window when it has one, else to every window
        // (each page keeps only its own root's tree). With a window, only its project's tree is
        // pushed: another project's tree would land in the wrong window and be dropped there, so
        // that project's window catches up on its own next event, action or `ready`.
        let scope = ctx.project().and_then(|p| p.root().ok());
        for p in host::projects().unwrap_or_default() {
            let root = p.root().unwrap_or_default();
            // run.json changed (an edit by hand, a checkout, the plugin's own save): the IDE's
            // Run widget lists the configurations as they are now.
            if all_changed || changed_files.contains(&root) {
                store::refresh_ide_list(&p);
            }
            if scope.as_ref().is_some_and(|s| *s != root) {
                continue;
            }
            if all_changed || changed_files.contains(&root) || native_changed.contains(&root) || (saved.contains(&root) && view::tree::tree_outdated(&root)) {
                view::push_tree(&p);
            }
        }
    }

    fn run_command(&mut self, command: &str, ctx: &Invocation, input: Option<&str>) -> Result<Option<String>, Error> {
        view::commands::run_command(command, ctx, input)
    }
}

impl Views for Main {
    fn render(&mut self, view: &str, _viewport: Option<Viewport>, _ctx: &Invocation) -> Result<View, Error> {
        if view == editor::DIALOG {
            return Ok(View::message("The configuration editor is shown by the plugin's page."));
        }
        if view == adapters::http_request::dialog::DIALOG {
            return Ok(View::message("The placeholders are shown by the plugin's page."));
        }
        if view == ports::dialog::DIALOG {
            return Ok(View::message("The ports are shown by the plugin's page."));
        }
        if view == monitor::view::VIEW {
            return Ok(View::message("The Monitor is shown by the plugin's page."));
        }
        if view == netmon::view::VIEW {
            return Ok(View::message("The Network Monitor is shown by the plugin's page."));
        }
        if view == httpview::VIEW {
            return Ok(View::message("The HTTP response is shown by the plugin's page."));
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
        if view == adapters::http_request::dialog::DIALOG {
            adapters::http_request::dialog::on_view_event(event, ctx);
            return Ok(());
        }
        if view == ports::dialog::DIALOG {
            ports::dialog::on_view_event(event, ctx);
            return Ok(());
        }
        if view == monitor::view::VIEW {
            monitor::view::on_view_event(event, ctx);
            return Ok(());
        }
        if view == netmon::view::VIEW {
            netmon::view::on_view_event(event, ctx);
            return Ok(());
        }
        if view == httpview::VIEW {
            httpview::on_view_event(event, ctx);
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
