//! 极简内存 TTL 缓存：列表页 / 详情 / 直播频道列表等，减轻上游压力。

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Instant;

use serde_json::Value;

pub struct TtlCache {
    inner: Mutex<HashMap<String, (Instant, Value)>>,
    cap: usize,
}

impl TtlCache {
    pub fn new(cap: usize) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            cap,
        }
    }

    pub fn get(&self, key: &str, ttl_secs: u64) -> Option<Value> {
        let g = self.inner.lock().ok()?;
        let (t, v) = g.get(key)?;
        if t.elapsed().as_secs() <= ttl_secs {
            Some(v.clone())
        } else {
            None
        }
    }

    pub fn clear(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.clear();
        }
    }

    pub fn put(&self, key: String, val: Value) {
        if let Ok(mut g) = self.inner.lock() {
            if g.len() >= self.cap {
                g.retain(|_, (t, _)| t.elapsed().as_secs() < 900);
                if g.len() >= self.cap {
                    g.clear();
                }
            }
            g.insert(key, (Instant::now(), val));
        }
    }
}
