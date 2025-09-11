use std::sync::Arc;
use std::collections::HashMap;
use crate::bank::{Bank, BankId, LoadPriority};
use crate::asset_manager::AssetManager;

/// Handles loading and unloading of banks
pub struct BankLoader {
    loaded_banks: HashMap<BankId, Arc<Bank>>,
    asset_manager: Arc<AssetManager>,
    memory_limit: usize,
    current_memory_usage: usize,
}

impl BankLoader {
    pub fn new(asset_manager: Arc<AssetManager>, memory_limit: usize) -> Self {
        Self {
            loaded_banks: HashMap::new(),
            asset_manager,
            memory_limit,
            current_memory_usage: 0,
        }
    }

    /// Load a bank into memory
    pub async fn load_bank(&mut self, mut bank: Bank) -> Result<Arc<Bank>, String> {
        // Check if already loaded
        if self.loaded_banks.contains_key(&bank.id) {
            return Ok(self.loaded_banks[&bank.id].clone());
        }

        // Calculate memory requirements
        let required_memory = bank.calculate_memory_usage();
        
        // Check memory limits
        if self.current_memory_usage + required_memory > self.memory_limit {
            // Try to free memory based on priority
            self.free_memory_for_priority(bank.load_priority, required_memory)?;
        }

        // Load all assets for this bank
        for cue in bank.cues.values() {
            // TODO: Load all assets referenced by cue
            // This would iterate through layers -> elements -> clips -> assets
        }

        bank.is_loaded = true;
        bank.memory_usage = required_memory;
        self.current_memory_usage += required_memory;

        let bank_arc = Arc::new(bank);
        self.loaded_banks.insert(bank_arc.id, bank_arc.clone());
        
        Ok(bank_arc)
    }

    /// Unload a bank from memory
    pub fn unload_bank(&mut self, bank_id: BankId) -> Result<(), String> {
        if let Some(bank) = self.loaded_banks.remove(&bank_id) {
            self.current_memory_usage -= bank.memory_usage;
            // TODO: Unload all assets for this bank from asset_manager
            Ok(())
        } else {
            Err(format!("Bank {} not loaded", bank_id))
        }
    }

    /// Free memory based on priority
    fn free_memory_for_priority(
        &mut self, 
        required_priority: LoadPriority, 
        required_memory: usize
    ) -> Result<(), String> {
        let mut freed_memory = 0;
        let mut banks_to_unload = Vec::new();

        // Find banks that can be unloaded (lower priority than required)
        for bank in self.loaded_banks.values() {
            if self.should_unload_for_priority(bank.load_priority, required_priority) {
                banks_to_unload.push(bank.id);
                freed_memory += bank.memory_usage;
                
                if freed_memory >= required_memory {
                    break;
                }
            }
        }

        if freed_memory < required_memory {
            return Err(format!(
                "Cannot free enough memory. Required: {}, Available: {}", 
                required_memory, 
                freed_memory
            ));
        }

        // Unload the banks
        for bank_id in banks_to_unload {
            self.unload_bank(bank_id)?;
        }

        Ok(())
    }

    /// Determine if a bank should be unloaded based on priority
    fn should_unload_for_priority(&self, current: LoadPriority, required: LoadPriority) -> bool {
        match (current, required) {
            (LoadPriority::Essential, _) => false, // Never unload essential
            (LoadPriority::OnDemand, LoadPriority::Essential) => true,
            (LoadPriority::Background, LoadPriority::Essential | LoadPriority::OnDemand) => true,
            (LoadPriority::Streaming, _) => true, // Streaming can always be unloaded
            _ => false,
        }
    }

    /// Get current memory usage
    pub fn memory_usage(&self) -> usize {
        self.current_memory_usage
    }

    /// Get memory limit
    pub fn memory_limit(&self) -> usize {
        self.memory_limit
    }

    /// List all loaded banks
    pub fn loaded_banks(&self) -> Vec<BankId> {
        self.loaded_banks.keys().copied().collect()
    }
}