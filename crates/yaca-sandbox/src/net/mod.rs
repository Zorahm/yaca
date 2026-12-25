//! Host-side network egress proxy, SSRF guard, and WFP loopback broker client/service.

pub mod broker_proto;
pub mod proxy;
pub mod ssrf;
pub mod wfp_client;
#[cfg(windows)]
pub mod wfp_service;
