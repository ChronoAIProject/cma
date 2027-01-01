//! Commands of an external binding, from its own credential to the admitted record.

use super::*;
use layer2_core::{
    sandbox::{
        binding::{
            test_support::{
                attach, context as binding_context, delete, fixture, profile, ready_conversation,
                ready_successor, request, reset_request, LocalAuthority,
            },
            BindingAccessService, BindingStore, ProvidedCredential,
        },
        store::AgentStore,
    },
    SubjectId,
};
use serde_json::json;

mod commands;
mod continuations;
mod events;
mod reset;
