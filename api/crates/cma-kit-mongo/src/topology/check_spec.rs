verus! {
    pub open spec fn transaction_server_supported(
        has_set_name: bool,
        msg: Option<&str>,
        max_wire_version: Option<i64>,
        result: Result<(), TopologyRefusal>,
    ) -> bool {
        let is_mongos = match msg {
            Some(message) => message@ == "isdbgrid"@,
            None => false,
        };
        if !has_set_name && !is_mongos {
            result == Err(TopologyRefusal::Standalone)
        } else {
            match max_wire_version {
                None => result == Err(TopologyRefusal::MissingMaxWireVersion),
                Some(version) => if version < 13 {
                    result == Err(TopologyRefusal::UnsupportedMaxWireVersion(version))
                } else {
                    result == Ok(())
                },
            }
        }
    }
}
