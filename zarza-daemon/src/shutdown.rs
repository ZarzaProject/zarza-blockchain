use tokio::sync::mpsc;
use tracing::{info, warn};
use crate::daemon::DaemonEvent;

pub struct ShutdownManager {
    event_sender: mpsc::UnboundedSender<DaemonEvent>,
    event_receiver: mpsc::UnboundedReceiver<DaemonEvent>,
    shutdown_requested: bool,
}

impl ShutdownManager {
    pub fn new() -> Self {
        let (event_sender, event_receiver) = mpsc::unbounded_channel();
        
        Self {
            event_sender,
            event_receiver,
            shutdown_requested: false,
        }
    }

    pub fn request_shutdown(&mut self) {
        if !self.shutdown_requested {
            self.shutdown_requested = true;
            info!("Shutdown requested");
            let _ = self.event_sender.send(DaemonEvent::ShutdownRequested);
        }
    }

    pub fn is_shutdown_requested(&self) -> bool {
        self.shutdown_requested
    }

    pub fn get_sender(&self) -> mpsc::UnboundedSender<DaemonEvent> {
        self.event_sender.clone()
    }

    pub fn get_receiver(&mut self) -> &mut mpsc::UnboundedReceiver<DaemonEvent> {
        &mut self.event_receiver
    }

    pub async fn graceful_shutdown<F, Fut>(&mut self, shutdown_fn: F) -> Result<(), String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        info!("Starting graceful shutdown");
        
        // Set shutdown flag
        self.shutdown_requested = true;
        
        // Execute shutdown function
        match shutdown_fn().await {
            Ok(()) => {
                info!("Graceful shutdown completed successfully");
                Ok(())
            }
            Err(e) => {
                warn!("Graceful shutdown encountered error: {}", e);
                Err(e)
            }
        }
    }

    pub async fn force_shutdown(&mut self) {
        warn!("Force shutdown initiated");
        self.shutdown_requested = true;
        
        // In a real implementation, this might:
        // - Kill all running tasks
        // - Force close network connections
        // - Flush critical data to disk
        
        std::process::exit(1);
    }

    pub async fn wait_for_shutdown_signal(&mut self) {
        while let Some(event) = self.event_receiver.recv().await {
            match event {
                DaemonEvent::ShutdownRequested => {
                    info!("Shutdown signal received");
                    break;
                }
                _ => {
                    // Ignore other events during shutdown wait
                }
            }
        }
    }
}

impl Default for ShutdownManager {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_shutdown_manager_creation() {
        let manager = ShutdownManager::new();
        assert!(!manager.is_shutdown_requested());
    }

    #[test]
    fn test_request_shutdown() {
        let mut manager = ShutdownManager::new();
        assert!(!manager.is_shutdown_requested());
        
        manager.request_shutdown();
        assert!(manager.is_shutdown_requested());
    }

    #[tokio::test]
    async fn test_graceful_shutdown() {
        let mut manager = ShutdownManager::new();
        
        let result = manager.graceful_shutdown(|| async {
            // Simulate successful shutdown
            Ok(())
        }).await;
        
        assert!(result.is_ok());
        assert!(manager.is_shutdown_requested());
    }

    #[tokio::test]
    async fn test_graceful_shutdown_with_error() {
        let mut manager = ShutdownManager::new();
        
        let result = manager.graceful_shutdown(|| async {
            // Simulate shutdown error
            Err("Shutdown failed".to_string())
        }).await;
        
        assert!(result.is_err());
        assert!(manager.is_shutdown_requested());
    }
}