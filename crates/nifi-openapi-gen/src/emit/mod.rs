mod api;
pub mod cli;
pub(crate) mod common;
pub mod dynamic;
#[allow(dead_code)] // Used by the emitter of the unified client.
pub(crate) mod enums;
pub mod integration;
pub mod method;
mod types;
pub(crate) mod types_shared;

pub use api::{emit_api, emit_api_with_prefix};
pub use cli::emit_cli;
pub use integration::{
    collect_endpoint_metadata, collect_enum_metadata, collect_query_param_metadata,
    emit_endpoint_availability_tests, emit_enum_coverage_tests, emit_field_presence_tests,
    emit_query_param_coverage_tests, tested_type_names,
};
pub use types::emit_types;
