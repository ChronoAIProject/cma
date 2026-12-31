use std::future::Future;

use http::Request;
use k8s_openapi::api::core::v1::PersistentVolumeClaim;
use kube::{api::PostParams, Api, Client};

use super::home_creation_policy::{
    home_post_dispatch, home_post_route, home_recovery_result, HomePostDispatch, HomePostRoute,
    HomeRecovery,
};

pub const DISPATCH_LABEL: &str = "cma/provider-home-dispatch";

pub enum HomePostEvidence {
    Acknowledged(PersistentVolumeClaim),
    Recovered(PersistentVolumeClaim),
}

#[derive(Debug)]
pub enum HomePostError<E> {
    Post(kube::Error),
    Recovery(E),
}

// formal: core — Dispatch the prepared or ordinary POST and allow optional readback without minting POST evidence. | provider::home_creation_policy::home_post_route
pub async fn post_home_claim<E>(
    api: &Api<PersistentVolumeClaim>,
    client: &Client,
    desired: &PersistentVolumeClaim,
    prepared: Option<Request<Vec<u8>>>,
    require_ack: bool,
    recover: impl Future<Output = Result<Option<PersistentVolumeClaim>, E>>,
) -> Result<HomePostEvidence, HomePostError<E>> {
    let response = match home_post_dispatch(prepared) {
        HomePostDispatch::Prepared(request) => client.request(request).await,
        HomePostDispatch::Ordinary => api.create(&PostParams::default(), desired).await,
    };
    match home_post_route(response, require_ack) {
        HomePostRoute::Acknowledged(claim) => Ok(HomePostEvidence::Acknowledged(claim)),
        HomePostRoute::Rejected(error) => Err(HomePostError::Post(error)),
        HomePostRoute::CheckForRecovery(error) => {
            match home_recovery_result(recover.await, error) {
                HomeRecovery::Existing(claim) => Ok(HomePostEvidence::Recovered(claim)),
                HomeRecovery::PostFailed(error) => Err(HomePostError::Post(error)),
                HomeRecovery::ReadFailed(error) => Err(HomePostError::Recovery(error)),
            }
        }
    }
}
