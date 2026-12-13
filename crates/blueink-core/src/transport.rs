use serde::{Deserialize, Serialize};

/// Layered Opportunistic Transport Tiers matching BlueInk's Smart-Switch specification.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub enum TransportTier {
    /// Priority 1: BLE Discovery + Wi-Fi Direct / AWDL (Zero internet, direct radio)
    DirectRadio = 1,
    /// Priority 2: mDNS + Local QUIC over LAN (Instant gigabit local transfer)
    LocalLanQuic = 2,
    /// Priority 3: STUN/ICE UDP Hole Punching over QUIC (Direct encrypted P2P across internet)
    InternetP2pQuic = 3,
    /// Priority 4: Blind E2E-encrypted DERP / Relay fallback (Strict NAT / CGNAT)
    EncryptedRelay = 4,
    /// Offline Mode: Serving pre-hydrated predictive cache locally
    OfflineCached = 5,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LinkCandidate {
    pub tier: TransportTier,
    pub endpoint: String,
    pub rtt_ms: u32,
    pub est_mbps: f32,
    pub available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmartSwitchRouter {
    pub active_tier: TransportTier,
    pub active_endpoint: String,
    pub candidates: Vec<LinkCandidate>,
    pub migrations: u64,
}

impl SmartSwitchRouter {
    pub fn new(candidates: Vec<LinkCandidate>) -> Self {
        let mut router = Self {
            active_tier: TransportTier::OfflineCached,
            active_endpoint: "local-ghost-cache".into(),
            candidates,
            migrations: 0,
        };
        router.elect_best_path();
        router
    }

    /// Selects the highest-priority healthy transport path without dropping active QUIC sessions.
    pub fn elect_best_path(&mut self) -> TransportTier {
        let best = self
            .candidates
            .iter()
            .filter(|c| c.available)
            .min_by_key(|c| (c.tier, c.rtt_ms));

        let (next_tier, next_ep) = match best {
            Some(c) => (c.tier, c.endpoint.clone()),
            None => (TransportTier::OfflineCached, "local-ghost-cache".into()),
        };

        if next_tier != self.active_tier || next_ep != self.active_endpoint {
            self.active_tier = next_tier;
            self.active_endpoint = next_ep;
            self.migrations += 1;
        }
        self.active_tier
    }

    pub fn set_tier_availability(&mut self, tier: TransportTier, available: bool) -> TransportTier {
        for c in &mut self.candidates {
            if c.tier == tier {
                c.available = available;
            }
        }
        self.elect_best_path()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_switch_migrates_seamlessly_from_lan_to_p2p_to_offline() {
        let mut router = SmartSwitchRouter::new(vec![
            LinkCandidate { tier: TransportTier::DirectRadio, endpoint: "awdl0:4433".into(), rtt_ms: 2, est_mbps: 450.0, available: false },
            LinkCandidate { tier: TransportTier::LocalLanQuic, endpoint: "192.168.1.42:4433".into(), rtt_ms: 1, est_mbps: 940.0, available: true },
            LinkCandidate { tier: TransportTier::InternetP2pQuic, endpoint: "udp://holepunch:4433".into(), rtt_ms: 38, est_mbps: 120.0, available: true },
            LinkCandidate { tier: TransportTier::EncryptedRelay, endpoint: "https://relay.blueink.local".into(), rtt_ms: 74, est_mbps: 45.0, available: true },
        ]);
        assert_eq!(router.active_tier, TransportTier::LocalLanQuic);

        // User walks out of office Wi-Fi onto 5G -> seamless QUIC path migration to P2P
        assert_eq!(router.set_tier_availability(TransportTier::LocalLanQuic, false), TransportTier::InternetP2pQuic);
        // Airplane mode -> gracefully enters OfflineCached serving Ghost Drive files locally
        router.set_tier_availability(TransportTier::InternetP2pQuic, false);
        assert_eq!(router.set_tier_availability(TransportTier::EncryptedRelay, false), TransportTier::OfflineCached);
        assert!(router.migrations >= 3);
    }
}
