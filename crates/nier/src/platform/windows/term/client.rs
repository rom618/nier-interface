use crate::platform::term_wire::{Request, Response};
use std::io;

pub fn call(_: &Request) -> io::Result<Response> {
    Err(crate::platform::not_built("term::client::call"))
}
