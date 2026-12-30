/// The first process uses the original Agent-lifetime operation IDs. Each
/// subsequent process pairs its Open and Close under one incarnation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentProcessAction {
    Open,
    Close,
}

impl AgentProcessAction {
    // formal: no decision — Emit the fixed, distinct label of each unit variant.
    fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Close => "close",
        }
    }

    // formal: no decision — Format the supplied slot and the action label with the fixed delimiters.
    pub fn prefix(self, agent: &str) -> String {
        format!("agent:{agent}:{}:", self.as_str())
    }

    // formal: blocked — Use the retained spelling for incarnation one and append the supplied decimal value for other incarnations. | wire encoding | The branch and formatted decimal output are unproved.
    pub fn operation_id(self, agent: &str, incarnation: u64) -> String {
        let prefix = self.prefix(agent);
        if incarnation == 1 {
            format!("{prefix}v1")
        } else {
            format!("{prefix}{incarnation}:v1")
        }
    }

    // formal: blocked — Match the exact slot and action, enforce 256 bytes and read the original first or a canonical decimal successor. | library conversion | Prefix and suffix slicing and unsigned decimal overflow are unproved.
    pub fn incarnation(self, agent: &str, operation_id: &str) -> Option<u64> {
        if operation_id.len() > 256 {
            return None;
        }
        let suffix = operation_id.strip_prefix(&self.prefix(agent))?;
        if suffix == "v1" {
            return Some(1);
        }
        let number = suffix.strip_suffix(":v1")?;
        if number.starts_with('0') || !number.bytes().all(|digit| digit.is_ascii_digit()) {
            return None;
        }
        number
            .parse::<u64>()
            .ok()
            .filter(|incarnation| *incarnation > 1)
    }
}
