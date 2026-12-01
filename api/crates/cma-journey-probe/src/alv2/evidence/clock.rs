use super::super::types::*;
use super::{Error, Result};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Elapsed {
    pub lower_ns: i128,
    pub upper_ns: i128,
}

impl Elapsed {
    pub fn strictly_ordered(self) -> Verdict {
        if self.lower_ns > 0 {
            Verdict::Pass
        } else if self.upper_ns <= 0 {
            Verdict::Fail
        } else {
            Verdict::Blocked
        }
    }

    pub fn at_most(self, limit: Ns) -> Verdict {
        if self.upper_ns < 0 || self.lower_ns > limit.get() as i128 {
            Verdict::Fail
        } else if self.lower_ns < 0 || self.upper_ns > limit.get() as i128 {
            Verdict::Blocked
        } else {
            Verdict::Pass
        }
    }
}

pub fn validate_stamp(stamp: &Stamp, clocks: &[Clock]) -> Result<()> {
    let clock = clocks
        .iter()
        .find(|clock| clock.id == stamp.clock_id)
        .ok_or(Error::Invalid("unknown clock"))?;
    if stamp.uncertainty_ns < clock.alignment_error_ns || stamp.uncertainty_ns < clock.resolution_ns
    {
        return Err(Error::Invalid("clock uncertainty"));
    }
    Ok(())
}

pub fn sample_latency(start: &Stamp, end: &Stamp, clocks: &[Clock]) -> Result<Elapsed> {
    validate_stamp(start, clocks)?;
    validate_stamp(end, clocks)?;
    if let (true, Some(a), Some(b)) = (start.clock_id == end.clock_id, start.mono_ns, end.mono_ns) {
        let elapsed = b.get() as i128 - a.get() as i128;
        return Ok(Elapsed {
            lower_ns: elapsed,
            upper_ns: elapsed,
        });
    }
    let elapsed = end.utc.unix_ns() - start.utc.unix_ns();
    let uncertainty = start.uncertainty_ns.get() as i128 + end.uncertainty_ns.get() as i128;
    Ok(Elapsed {
        lower_ns: elapsed - uncertainty,
        upper_ns: elapsed + uncertainty,
    })
}
