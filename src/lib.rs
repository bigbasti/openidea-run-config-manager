//! Run Configuration Manager for OpenIDEA.

use openidea_plugin::views::{View, ViewEvent, Viewport, Views};
use openidea_plugin::{
    register_plugin, Context, Error, ExecutionConfigurations, Invocation, Plugin, PluginExecutionConfiguration,
};

pub mod adapters;
pub mod caps;
pub mod launch;
pub mod runs;
pub mod model;
pub mod envfile;
pub mod store;
pub mod util;
pub mod vars;

#[derive(Default)]
pub struct Main;

impl Plugin for Main {
    fn activate(&mut self, ctx: &Context) -> Result<(), Error> {
        caps::set(&ctx.capabilities);
        runs::on_activate();
        Ok(())
    }

    fn handle_events(&mut self, events: &[openidea_plugin::Event], _ctx: &Invocation) {
        for e in events {
            runs::on_event(e);
        }
    }

    fn run_command(&mut self, _command: &str, _ctx: &Invocation, _input: Option<&str>) -> Result<Option<String>, Error> {
        Ok(None)
    }
}

impl Views for Main {
    fn render(&mut self, _view: &str, _viewport: Option<Viewport>, _ctx: &Invocation) -> Result<View, Error> {
        Ok(View::message(""))
    }

    fn handle(&mut self, _view: &str, _event: ViewEvent, _ctx: &Invocation) -> Result<(), Error> {
        Ok(())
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
