//! What changed between the NiFi versions, checked against the version of the server.

mod helpers;

include!(concat!(env!("OUT_DIR"), "/enum_coverage.rs"));
include!(concat!(env!("OUT_DIR"), "/endpoint_availability.rs"));
include!(concat!(env!("OUT_DIR"), "/field_presence.rs"));
include!(concat!(env!("OUT_DIR"), "/query_param_coverage.rs"));
