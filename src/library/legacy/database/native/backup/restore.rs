//! Restore only the exact two sanitized images authenticated by the caller's
//! saved digest. Never activate a data directory, run migrations or edit config.
use super::{
    CHANGE, DIGEST, Library, Output, Result, STORES, Value, Verified, json, result, transfer,
};
use std::path::Path;

impl Verified {
    pub(super) fn restore(mut self, target: &Path) -> Result<Value> {
        let mut out = Output::create(&self.pair.root, target)?;
        let copy = (|| {
            for (store, input) in STORES.iter().zip(&mut self.pair.stores) {
                // On Unix a concurrent writer can ignore advisory locks.
                // Rehash this bounded snapshot before any bytes reach disk.
                let mut bytes = Vec::with_capacity(input.len as usize);
                let digest =
                    transfer(&mut input.file, input.len, &mut bytes).map_err(|_| CHANGE)?;
                if digest != input.digest {
                    return Err(CHANGE);
                }
                out.write(store.file, &bytes)?;
            }
            Ok(())
        })();
        if let Err(error) = copy {
            return Err(out.fail(error));
        }
        out.publish(false, || self.check())?;
        let mut value = result("backup_restored", &self.bytes);
        value["activated"] = json!(false);
        value["message"] = json!(
            "两库已恢复到新目录，当前数据目录未切换。请核对记录，按需重新输入模型密钥和授权外部目录。"
        );
        Ok(value)
    }
}

impl Library {
    pub fn restore_native_backup(
        source: &Path,
        target: &Path,
        expected_manifest_sha256: &str,
        confirm: bool,
    ) -> Result<Value> {
        if !confirm {
            return Err("恢复离线备份需要 --confirm。");
        }
        if expected_manifest_sha256.len() != 64
            || !expected_manifest_sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit())
        {
            return Err(DIGEST);
        }
        Verified::read(source, Some(expected_manifest_sha256))?.restore(target)
    }
}
