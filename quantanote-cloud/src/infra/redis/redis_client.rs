use super::redis_key::RedisKey;
use redis::aio::MultiplexedConnection;
use redis::{AsyncCommands, Client};
use serde::Serialize;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// 单容器自托管模式的内存键值条目：(value, 过期时间)
type MemoryEntry = (String, Option<Instant>);
type MemoryMap = Arc<std::sync::Mutex<HashMap<String, MemoryEntry>>>;

#[derive(Clone)]
enum Backend {
    Redis(Arc<Mutex<MultiplexedConnection>>),
    /// 进程内内存实现：用于无 Redis 依赖的单容器部署。
    /// 服务重启后键全部丢失（refresh token/验证码失效，需重新登录），单实例语义下安全。
    Memory(MemoryMap),
}

/// Redis 客户端（MultiplexedConnection 或进程内存后端）
#[derive(Clone)]
pub struct RedisClient {
    backend: Backend,
}

impl RedisClient {
    /// 创建 Redis 客户端；传入 "memory://" 使用进程内内存后端（无需 Redis 服务）。
    pub async fn new(url: &str) -> redis::RedisResult<Self> {
        if url.eq_ignore_ascii_case("memory://") {
            return Ok(Self {
                backend: Backend::Memory(Arc::new(std::sync::Mutex::new(HashMap::new()))),
            });
        }
        let client = Client::open(url)?;
        let conn = client.get_multiplexed_async_connection().await?;
        Ok(Self {
            backend: Backend::Redis(Arc::new(Mutex::new(conn))),
        })
    }

    fn memory_get(map: &MemoryMap, key: &str) -> Option<String> {
        let mut guard = map.lock().expect("lock memory store");
        match guard.get(key) {
            Some((value, expires_at)) => match expires_at {
                Some(deadline) if *deadline <= Instant::now() => {
                    guard.remove(key);
                    None
                }
                _ => Some(value.clone()),
            },
            None => None,
        }
    }

    fn memory_set(map: &MemoryMap, key: &str, value: &str, ttl: Option<u64>) {
        let mut guard = map.lock().expect("lock memory store");
        let expires_at = ttl.map(|seconds| Instant::now() + Duration::from_secs(seconds));
        guard.insert(key.to_string(), (value.to_string(), expires_at));
    }

    /// 设置字符串值
    pub async fn set(&self, k: &str, v: &str) -> redis::RedisResult<()> {
        match &self.backend {
            Backend::Redis(conn) => {
                let mut c = conn.lock().await;
                c.set(k, v).await
            }
            Backend::Memory(map) => {
                Self::memory_set(map, k, v, None);
                Ok(())
            }
        }
    }

    /// 获取字符串值
    pub async fn get(&self, k: &str) -> redis::RedisResult<Option<String>> {
        match &self.backend {
            Backend::Redis(conn) => {
                let mut c = conn.lock().await;
                c.get(k).await
            }
            Backend::Memory(map) => Ok(Self::memory_get(map, k)),
        }
    }

    /// 设置字符串值并指定过期时间（秒）
    pub async fn set_ex(&self, k: &str, v: &str, seconds: u64) -> redis::RedisResult<()> {
        match &self.backend {
            Backend::Redis(conn) => {
                let mut c = conn.lock().await;
                c.set_ex(k, v, seconds).await
            }
            Backend::Memory(map) => {
                Self::memory_set(map, k, v, Some(seconds));
                Ok(())
            }
        }
    }

    /// 删除键
    pub async fn del(&self, k: &str) -> redis::RedisResult<()> {
        match &self.backend {
            Backend::Redis(conn) => {
                let mut c = conn.lock().await;
                c.del(k).await
            }
            Backend::Memory(map) => {
                map.lock().expect("lock memory store").remove(k);
                Ok(())
            }
        }
    }

    /// 设置键的过期时间（秒）
    pub async fn expire(&self, k: &str, seconds: u64) -> redis::RedisResult<()> {
        match &self.backend {
            Backend::Redis(conn) => {
                let mut c = conn.lock().await;
                c.expire(k, seconds as i64).await
            }
            Backend::Memory(map) => {
                let mut guard = map.lock().expect("lock memory store");
                if let Some(entry) = guard.get_mut(k) {
                    entry.1 = Some(Instant::now() + Duration::from_secs(seconds));
                }
                Ok(())
            }
        }
    }

    /// 使用 RedisKey 设置 JSON 值
    pub async fn set_key<T: Serialize>(&self, key: &RedisKey, value: &T) -> redis::RedisResult<()> {
        let json = serde_json::to_string(value).map_err(|e| {
            redis::RedisError::from((
                redis::ErrorKind::TypeError,
                "JSON serialization failed",
                e.to_string(),
            ))
        })?;
        self.set(&key.build(), &json).await
    }

    /// 使用 RedisKey 设置 JSON 值并指定过期时间（秒）
    pub async fn set_key_ex<T: Serialize>(
        &self,
        key: &RedisKey,
        value: &T,
        expiration_seconds: u64,
    ) -> redis::RedisResult<()> {
        let json = serde_json::to_string(value).map_err(|e| {
            redis::RedisError::from((
                redis::ErrorKind::TypeError,
                "JSON serialization failed",
                e.to_string(),
            ))
        })?;
        self.set_ex(&key.build(), &json, expiration_seconds).await
    }

    /// 使用 RedisKey 获取字符串值
    pub async fn get_key(&self, key: &RedisKey) -> redis::RedisResult<Option<String>> {
        self.get(&key.build()).await
    }

    /// 使用 RedisKey 获取并反序列化 JSON 值
    pub async fn get_key_json<T: for<'de> serde::Deserialize<'de>>(
        &self,
        key: &RedisKey,
    ) -> redis::RedisResult<Option<T>> {
        let json = self.get(&key.build()).await?;
        match json {
            Some(data) => {
                let value = serde_json::from_str(&data).map_err(|e| {
                    redis::RedisError::from((
                        redis::ErrorKind::TypeError,
                        "JSON deserialization failed",
                        e.to_string(),
                    ))
                })?;
                Ok(Some(value))
            }
            None => Ok(None),
        }
    }

    /// 使用 RedisKey 删除键
    pub async fn delete_key(&self, key: &RedisKey) -> redis::RedisResult<()> {
        self.del(&key.build()).await
    }

    /// 使用 RedisKey 检查键是否存在
    pub async fn exists_key(&self, key: &RedisKey) -> redis::RedisResult<bool> {
        Ok(self.get(&key.build()).await?.is_some())
    }

    /// 使用 RedisKey 设置键的过期时间（秒）
    pub async fn expire_key(&self, key: &RedisKey, seconds: u64) -> redis::RedisResult<()> {
        self.expire(&key.build(), seconds).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_backend_set_get_expire_and_delete() {
        let client = RedisClient::new("memory://").await.unwrap();

        client.set("k", "v").await.unwrap();
        assert_eq!(client.get("k").await.unwrap().as_deref(), Some("v"));

        client.set_ex("t", "1", 60).await.unwrap();
        assert!(client.exists_key_by_raw("t").await.unwrap());

        client.expire("t", 0).await.unwrap();
        // ttl=0 立即过期
        assert_eq!(client.get("t").await.unwrap(), None);

        client.del("k").await.unwrap();
        assert_eq!(client.get("k").await.unwrap(), None);
    }

    impl RedisClient {
        async fn exists_key_by_raw(&self, key: &str) -> redis::RedisResult<bool> {
            Ok(self.get(key).await?.is_some())
        }
    }
}
