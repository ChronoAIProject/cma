verus! {

pub open spec fn full_log_turn_rule(turn: FullLogTurn, refused: usize, settles: bool) -> bool {
    settles <==> refused != 0 && turn == (FullLogTurn {
        running: true, failed: false, stopping: false, cleaning: false, settled: true, output_current: true,
    })
}

pub open spec fn capacity_settlement_rule(
    requested: CapacitySettlement, rows: usize, limit: usize, closed: bool, terminals: usize,
    settlement: CapacitySettlement,
) -> bool {
    let whole = closed && terminals == 1 && rows <= limit;
    match settlement {
        CapacitySettlement::Native => requested is Native && whole,
        CapacitySettlement::Failure => requested is Failure || (requested is Native && !whole),
        CapacitySettlement::Private => requested is Private,
    }
}

pub open spec fn smaller_settlement_rule(refused: CapacitySettlement, output: bool, next: Option<CapacitySettlement>) -> bool {
    match next {
        Some(CapacitySettlement::Native) => false,
        Some(CapacitySettlement::Failure) => refused is Native,
        Some(CapacitySettlement::Private) => refused is Failure && output,
        None => refused is Private || (refused is Failure && !output),
    }
}

}
