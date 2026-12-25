use super::runner::HostLink;
use crate::platform::term::client;
use crate::platform::term_wire::{Request, Response};
use std::io;
use std::path::{Path, PathBuf};

/// The host of this user, over its named pipe.
#[derive(Default)]
pub struct PipeLink {
    other: Option<(String, PathBuf)>,
}

impl PipeLink {
    /// Another host and the program to start it from, for tests.
    pub fn at(suffix: &str, program: &Path) -> Self {
        Self { other: Some((suffix.to_string(), program.to_path_buf())) }
    }
}

impl HostLink for PipeLink {
    fn call(&self, request: &Request) -> io::Result<Response> {
        let suffix = match &self.other {
            Some((suffix, _)) => suffix.clone(),
            None => client::host_suffix()?,
        };
        if matches!(request, Request::NewSession { .. }) {
            client::retire_other_build(&suffix, client::BUILD)?;
        }
        client::call_at(&suffix, request)
    }

    fn start(&self) -> io::Result<()> {
        match &self.other {
            Some((suffix, program)) => client::start_from(program, suffix),
            None => client::start(),
        }
    }
}
