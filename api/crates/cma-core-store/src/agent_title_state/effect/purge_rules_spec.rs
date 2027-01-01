verus! {

pub open spec fn title_purge_route_rule<T>(custody: TitlePurgeCustody<T>, route: TitlePurgeRoute) -> bool {
    match route {
        TitlePurgeRoute::Skip => custody is Legacy || custody is Ready,
        TitlePurgeRoute::VerifyProvenance => custody is LegacyUnknown || custody matches TitlePurgeCustody::Retained { result: Some(_), .. },
        TitlePurgeRoute::CheckDeadline(expires) => custody == (TitlePurgeCustody::Retained { result: None::<T>, expires }),
    }
}

pub open spec fn title_purge_deadline_rule(expires: u64, deadline: Option<i64>) -> bool {
    match deadline {
        Some(deadline) => deadline as int == expires as int,
        None => expires as int > i64::MAX as int,
    }
}

pub open spec fn title_purge_elapsed_rule(now: i64, deadline: i64, elapsed: bool) -> bool {
    elapsed <==> deadline as int <= now as int
}

pub open spec fn title_purge_identity_rule<E>(row: Option<Result<(), E>>, identity: TitlePurgeIdentity<E>) -> bool {
    match identity {
        TitlePurgeIdentity::Kept => row.is_some() && row.unwrap().is_ok(),
        TitlePurgeIdentity::Missing => row.is_none(),
        TitlePurgeIdentity::Unreadable(error) => row == Some(Err::<(), E>(error)),
    }
}

}
