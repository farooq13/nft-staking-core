use anchor_lang::prelude::*;
use mpl_core::types::ExternalValidationResult;

pub const SECONDS_PER_DAY: i64 = 86_400;
pub const TRANSFER_OPEN_HOUR_UTC: i64 = 9;
pub const TRANSFER_CLOSE_HOUR_UTC: i64 = 17;
pub const CRANK_BOUNDARY_WINDOW_SECONDS: i64 = 15 * 60;
pub const CRANK_REWARD_LAMPORTS: u64 = 1_000_000;

const ORACLE_VALIDATION_V1: u8 = 1;
const RESULT_APPROVED: u8 = 0;
const RESULT_REJECTED: u8 = 1;
const RESULT_PASS: u8 = 2;

#[account]
pub struct OracleState {
    pub validation_version: u8,
    pub create_result: u8,
    pub transfer_result: u8,
    pub burn_result: u8,
    pub update_result: u8,
    pub last_rewarded_boundary: i64,
}

impl OracleState {
    pub const SPACE: usize = 8 + 5 + 8;

    pub fn new(timestamp: i64) -> Self {
        // Keep these serialized bytes compatible with mpl_core::OracleValidation::V1.
        let mut state = Self {
            validation_version: ORACLE_VALIDATION_V1,
            create_result: RESULT_PASS,
            transfer_result: RESULT_PASS,
            burn_result: RESULT_PASS,
            update_result: RESULT_PASS,
            last_rewarded_boundary: i64::MIN,
        };
        state.set_transfer_result(transfer_result_at(timestamp));
        state
    }

    pub fn set_transfer_result(&mut self, result: ExternalValidationResult) {
        self.validation_version = ORACLE_VALIDATION_V1;
        self.create_result = RESULT_PASS;
        self.transfer_result = match result {
            ExternalValidationResult::Approved => RESULT_APPROVED,
            ExternalValidationResult::Rejected => RESULT_REJECTED,
            ExternalValidationResult::Pass => RESULT_PASS,
        };
        self.burn_result = RESULT_PASS;
        self.update_result = RESULT_PASS;
    }

    pub fn transfer_is_approved(&self) -> bool {
        self.transfer_result == RESULT_APPROVED
    }
}

pub fn transfer_result_at(timestamp: i64) -> ExternalValidationResult {
    let seconds_in_day = timestamp.rem_euclid(SECONDS_PER_DAY);
    let open = TRANSFER_OPEN_HOUR_UTC * 3_600;
    let close = TRANSFER_CLOSE_HOUR_UTC * 3_600;

    if (open..close).contains(&seconds_in_day) {
        ExternalValidationResult::Approved
    } else {
        ExternalValidationResult::Rejected
    }
}

pub fn rewardable_boundary_at(timestamp: i64) -> Option<i64> {
    let day_start = timestamp
        .div_euclid(SECONDS_PER_DAY)
        .checked_mul(SECONDS_PER_DAY)?;
    let open_boundary = TRANSFER_OPEN_HOUR_UTC * 3_600;
    let close_boundary = TRANSFER_CLOSE_HOUR_UTC * 3_600;
    let boundaries = [
        day_start.checked_add(open_boundary),
        day_start.checked_add(close_boundary),
        day_start
            .checked_add(SECONDS_PER_DAY)
            .and_then(|next_day| next_day.checked_add(open_boundary)),
    ];

    boundaries
        .into_iter()
        .flatten()
        .min_by_key(|boundary| boundary.abs_diff(timestamp))
        .filter(|boundary| boundary.abs_diff(timestamp) <= CRANK_BOUNDARY_WINDOW_SECONDS as u64)
}

pub fn unpaid_reward_boundary_at(timestamp: i64, last_rewarded_boundary: i64) -> Option<i64> {
    rewardable_boundary_at(timestamp).filter(|boundary| *boundary != last_rewarded_boundary)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpl_core::types::OracleValidation;

    fn state_validation_at(timestamp: i64) -> OracleValidation {
        OracleValidation::V1 {
            create: ExternalValidationResult::Pass,
            transfer: transfer_result_at(timestamp),
            burn: ExternalValidationResult::Pass,
            update: ExternalValidationResult::Pass,
        }
    }

    #[test]
    fn transfer_is_approved_only_inside_utc_window() {
        assert_eq!(
            transfer_result_at(9 * 3_600),
            ExternalValidationResult::Approved
        );
        assert_eq!(
            transfer_result_at(16 * 3_600 + 59 * 60 + 59),
            ExternalValidationResult::Approved
        );
        assert_eq!(
            transfer_result_at(8 * 3_600 + 59 * 60 + 59),
            ExternalValidationResult::Rejected
        );
        assert_eq!(
            transfer_result_at(17 * 3_600),
            ExternalValidationResult::Rejected
        );
        assert_eq!(transfer_result_at(-1), ExternalValidationResult::Rejected);
    }

    #[test]
    fn boundary_reward_window_includes_open_and_close_edges() {
        let open = 9 * 3_600;
        let close = 17 * 3_600;
        assert_eq!(rewardable_boundary_at(open), Some(open));
        assert_eq!(
            rewardable_boundary_at(open - CRANK_BOUNDARY_WINDOW_SECONDS),
            Some(open)
        );
        assert_eq!(
            rewardable_boundary_at(close + CRANK_BOUNDARY_WINDOW_SECONDS),
            Some(close)
        );
        assert_eq!(
            rewardable_boundary_at(open - CRANK_BOUNDARY_WINDOW_SECONDS - 1),
            None
        );
    }

    #[test]
    fn boundary_reward_can_only_be_claimed_once_per_boundary() {
        let open = 9 * 3_600;
        assert_eq!(unpaid_reward_boundary_at(open, i64::MIN), Some(open));
        assert_eq!(unpaid_reward_boundary_at(open + 60, open), None);
        assert_eq!(
            unpaid_reward_boundary_at(17 * 3_600, open),
            Some(17 * 3_600)
        );
    }

    #[test]
    fn validation_passes_non_transfer_lifecycle_events() {
        assert_eq!(
            state_validation_at(12 * 3_600),
            OracleValidation::V1 {
                create: ExternalValidationResult::Pass,
                transfer: ExternalValidationResult::Approved,
                burn: ExternalValidationResult::Pass,
                update: ExternalValidationResult::Pass,
            }
        );
    }

    #[test]
    fn oracle_validation_is_serialized_at_anchor_offset() {
        let state = OracleState::new(12 * 3_600);
        let mut data = Vec::new();
        state.try_serialize(&mut data).unwrap();

        assert_eq!(data.len(), OracleState::SPACE);
        assert_eq!(
            OracleValidation::try_from_slice(&data[8..13]).unwrap(),
            state_validation_at(12 * 3_600)
        );
    }
}
