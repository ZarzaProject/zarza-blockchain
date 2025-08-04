use tracing::{info, debug};

pub struct DifficultyAdjuster {
    adjustment_interval: u64,
    target_block_time: u64, // in seconds
}

impl DifficultyAdjuster {
    pub fn new(adjustment_interval: u64, target_block_time: u64) -> Self {
        Self {
            adjustment_interval,
            target_block_time,
        }
    }

    pub fn calculate_new_difficulty(&self, current_difficulty: u64, actual_time: u64) -> u64 {
        let target_time = self.adjustment_interval * self.target_block_time;
        
        debug!(
            "Difficulty adjustment: actual_time={}, target_time={}, current_difficulty={}",
            actual_time, target_time, current_difficulty
        );

        if actual_time == 0 {
            return current_difficulty;
        }

        // Calculate the ratio of actual time to target time
        let ratio = actual_time as f64 / target_time as f64;
        
        let new_difficulty = if ratio > 2.0 {
            // Blocks are taking too long, decrease difficulty
            let adjustment_factor = ratio.min(4.0); // Limit to 4x easier
            (current_difficulty as f64 / adjustment_factor) as u64
        } else if ratio < 0.5 {
            // Blocks are too fast, increase difficulty
            let adjustment_factor = (1.0 / ratio).min(4.0); // Limit to 4x harder
            (current_difficulty as f64 * adjustment_factor) as u64
        } else {
            // Time is within acceptable range, small adjustment
            (current_difficulty as f64 / ratio) as u64
        };

        // Ensure difficulty doesn't go below minimum
        let min_difficulty = 100u64;
        let adjusted_difficulty = new_difficulty.max(min_difficulty);

        info!(
            "Difficulty adjusted from {} to {} (ratio: {:.2})",
            current_difficulty, adjusted_difficulty, ratio
        );

        adjusted_difficulty
    }

    pub fn get_target_block_time(&self) -> u64 {
        self.target_block_time
    }

    pub fn get_adjustment_interval(&self) -> u64 {
        self.adjustment_interval
    }

    pub fn calculate_next_adjustment_height(&self, current_height: u64) -> u64 {
        let next_adjustment = ((current_height / self.adjustment_interval) + 1) * self.adjustment_interval;
        next_adjustment
    }

    pub fn blocks_until_adjustment(&self, current_height: u64) -> u64 {
        let next_adjustment = self.calculate_next_adjustment_height(current_height);
        next_adjustment - current_height
    }

    pub fn estimate_time_to_adjustment(&self, current_height: u64, current_block_time: u64) -> u64 {
        let blocks_remaining = self.blocks_until_adjustment(current_height);
        blocks_remaining * current_block_time
    }
}

#[derive(Debug, Clone)]
pub struct DifficultyStats {
    pub current_difficulty: u64,
    pub blocks_until_adjustment: u64,
    pub estimated_adjustment_time: u64,
    pub average_block_time: u64,
    pub hash_rate_estimate: f64,
}

impl DifficultyStats {
    pub fn new(
        current_difficulty: u64,
        current_height: u64,
        adjuster: &DifficultyAdjuster,
        recent_block_times: &[u64],
    ) -> Self {
        let blocks_until_adjustment = adjuster.blocks_until_adjustment(current_height);
        
        let average_block_time = if recent_block_times.is_empty() {
            adjuster.get_target_block_time()
        } else {
            recent_block_times.iter().sum::<u64>() / recent_block_times.len() as u64
        };

        let estimated_adjustment_time = blocks_until_adjustment * average_block_time;
        
        // Rough hash rate estimate (hashes per second)
        let hash_rate_estimate = if average_block_time > 0 {
            current_difficulty as f64 / average_block_time as f64
        } else {
            0.0
        };

        Self {
            current_difficulty,
            blocks_until_adjustment,
            estimated_adjustment_time,
            average_block_time,
            hash_rate_estimate,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_difficulty_adjuster_creation() {
        let adjuster = DifficultyAdjuster::new(2016, 60);
        assert_eq!(adjuster.get_adjustment_interval(), 2016);
        assert_eq!(adjuster.get_target_block_time(), 60);
    }

    #[test]
    fn test_difficulty_increase() {
        let adjuster = DifficultyAdjuster::new(10, 60);
        let current_difficulty = 1000;
        let actual_time = 300; // 30 seconds per block (too fast)
        let target_time = 600; // 60 seconds per block
        
        let new_difficulty = adjuster.calculate_new_difficulty(current_difficulty, actual_time);
        assert!(new_difficulty > current_difficulty);
    }

    #[test]
    fn test_difficulty_decrease() {
        let adjuster = DifficultyAdjuster::new(10, 60);
        let current_difficulty = 1000;
        let actual_time = 1200; // 120 seconds per block (too slow)
        
        let new_difficulty = adjuster.calculate_new_difficulty(current_difficulty, actual_time);
        assert!(new_difficulty < current_difficulty);
    }

    #[test]
    fn test_difficulty_minimum() {
        let adjuster = DifficultyAdjuster::new(10, 60);
        let current_difficulty = 200;
        let actual_time = 6000; // Very slow blocks
        
        let new_difficulty = adjuster.calculate_new_difficulty(current_difficulty, actual_time);
        assert!(new_difficulty >= 100); // Minimum difficulty
    }

    #[test]
    fn test_blocks_until_adjustment() {
        let adjuster = DifficultyAdjuster::new(100, 60);
        
        assert_eq!(adjuster.blocks_until_adjustment(50), 50);
        assert_eq!(adjuster.blocks_until_adjustment(99), 1);
        assert_eq!(adjuster.blocks_until_adjustment(100), 100);
        assert_eq!(adjuster.blocks_until_adjustment(150), 50);
    }
}