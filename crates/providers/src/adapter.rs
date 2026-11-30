use agent_runner_config::ProviderConfig;
use agent_runner_process::CapturedOutput;

use crate::types::{Capabilities, ExecutionOutcome, ExecutionRequest, Invocation, ProviderEvent};

pub trait EventParser: Send {
    fn on_line(&mut self, line: &str) -> Vec<ProviderEvent>;
    fn finish(self: Box<Self>, output: &CapturedOutput) -> ExecutionOutcome;
}

pub trait Adapter: Send + Sync {
    fn id(&self) -> &str;
    fn display_name(&self) -> &str;
    fn default_program(&self) -> &str;
    fn capabilities(&self) -> Capabilities;
    fn invocation(&self, request: &ExecutionRequest, config: &ProviderConfig) -> Invocation;
    fn parser(&self) -> Box<dyn EventParser>;
    fn auth_status_args(&self) -> Option<Vec<String>> {
        None
    }
    fn interpret_auth_status(&self, _output: &CapturedOutput) -> (Option<bool>, Option<String>) {
        (None, None)
    }
}
