// SPDX-License-Identifier: MIT OR Apache-2.0
//! 内部小工具：文件名常量、时钟、随机名、目录落盘与输入校验（不含不安全代码、无新增依赖）。

use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read};
use std::path::{Component, Path};
use std::time::{SystemTime, UNIX_EPOCH};

use ring::rand::{SecureRandom, SystemRandom};

/// 历史库主文件名（`03` §2）。
pub(crate) const DB_FILE_NAME: &str = "gridyard.db";
/// 历史库预写日志副文件名。
pub(crate) const DB_WAL_NAME: &str = "gridyard.db-wal";
/// 历史库共享内存副文件名。
pub(crate) const DB_SHM_NAME: &str = "gridyard.db-shm";
/// 信任库文件名（`03` §5，`0600`）。
pub(crate) const TRUST_PINS_NAME: &str = "trust_pins.json";

/// 十六进制小写字母表。
const HEX: &[u8; 16] = b"0123456789abcdef";

/// Unix 纪元毫秒；时钟早于纪元时取 `0`（仅用于文件命名与 `applied_at_ms`）。
pub(crate) fn now_ms() -> u64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
        Err(_) => 0,
    }
}

/// 16 B CSPRNG 随机数的 32 位小写 hex（`ring::rand`）；读不到随机源即返回错误，绝不退化。
pub(crate) fn random_hex32() -> io::Result<String> {
    let random = SystemRandom::new();
    let mut bytes = [0_u8; 16];
    random
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("system random source unavailable"))?;
    if bytes == [0_u8; 16] {
        return Err(io::Error::other("random source yielded an all-zero buffer"));
    }
    let mut encoded = String::with_capacity(32);
    for byte in bytes {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    Ok(encoded)
}

/// 对目录做一次 `fsync`，使其目录项变更落盘。
///
/// Unix 上目录 `fsync` 受支持，失败原样传播；Windows 不支持对目录句柄刷新缓冲区，视为尽力而为
/// （[`gridyard_fs_atomic::publish_once`] 在每次改名后已自行做过目录落盘）。
pub(crate) fn sync_dir(dir: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        // Windows does not support flushing a directory handle through the standard
        // `File` API. Keep the documented best-effort boundary without attempting
        // to open a directory as a regular file.
        let _ = dir;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        File::open(dir)?.sync_all()
    }
}

/// 确保 `path` 是已存在的目录；缺失时递归创建，本进程新建的目录权限为 `0700`（Unix）。
pub(crate) fn ensure_dir_all(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)
        .map(|metadata| metadata.is_dir())
        .unwrap_or(false)
    {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(path)
}

/// 路径所指的名字当前是否存在（不跟随符号链接；`NotFound` 之外的原样传播）。
pub(crate) fn path_exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(err),
    }
}

/// Unix 下把本进程新建的数据库类文件收紧为 `0600`（尽力而为：目录本身已受 `0700` 保护）。
#[cfg(unix)]
pub(crate) fn restrict_to_owner(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(path, Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub(crate) fn restrict_to_owner(path: &Path) {
    let _ = path;
}

/// 读取文件前 `len` 字节；文件不足 `len` 字节时返回实际读到的部分。
pub(crate) fn read_prefix(path: &Path, len: usize) -> io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut buffer = vec![0_u8; len];
    let mut filled = 0;
    while filled < len {
        let read = file.read(&mut buffer[filled..])?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    buffer.truncate(filled);
    Ok(buffer)
}

/// 独占创建（`create_new(true)`，Unix 权限 `0600`）一个临时文件，返回其路径与已打开的句柄。
///
/// 名字由 `make_name` 生成（通常含进程号、序号与随机串）；撞上既有名字（`AlreadyExists`）时换名
/// 重试，至多 `max_attempts` 次。写入、落盘、发布与失败清理由调用方负责。
pub(crate) fn create_temp_exclusive(
    dir: &Path,
    max_attempts: u32,
    mut make_name: impl FnMut() -> io::Result<String>,
) -> io::Result<(std::path::PathBuf, File)> {
    let mut exhausted: Option<io::Error> = None;
    for _ in 0..max_attempts {
        let name = make_name()?;
        let path = dir.join(name);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => exhausted = Some(err),
            Err(err) => return Err(err),
        }
    }
    Err(exhausted.unwrap_or_else(|| io::Error::other("temporary name attempts exhausted")))
}

/// 是否为指定长度的纯小写 hex 字符串。
pub(crate) fn is_lower_hex(text: &str, len: usize) -> bool {
    text.len() == len
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// 把 64 位小写 hex 解码为 32 B；长度或字符不合法返回 `None`。
pub(crate) fn decode_hex32(text: &str) -> Option<[u8; 32]> {
    if !is_lower_hex(text, 64) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut out = [0_u8; 32];
    for (index, slot) in out.iter_mut().enumerate() {
        let high = HEX.iter().position(|digit| *digit == bytes[index * 2]);
        let low = HEX.iter().position(|digit| *digit == bytes[index * 2 + 1]);
        match (high, low) {
            (Some(high), Some(low)) => *slot = ((high as u8) << 4) | low as u8,
            _ => return None,
        }
    }
    Some(out)
}

/// 是否为小写带连字符 UUID（`8-4-4-4-12`，`chat_messages.msg_id` 口径）。
pub(crate) fn is_lower_uuid(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 36 {
        return false;
    }
    bytes.iter().enumerate().all(|(index, byte)| {
        if matches!(index, 8 | 13 | 18 | 23) {
            *byte == b'-'
        } else {
            matches!(byte, b'0'..=b'9' | b'a'..=b'f')
        }
    })
}

/// 是否为 `02` §2.1 规范码形态：`^[A-Z][A-Za-z0-9]*$`，长度 `1..=64`。
pub(crate) fn is_canonical_error_code(text: &str) -> bool {
    let bytes = text.as_bytes();
    match bytes.first() {
        Some(first) if first.is_ascii_uppercase() => {}
        _ => return false,
    }
    bytes.len() <= 64 && bytes[1..].iter().all(|byte| byte.is_ascii_alphanumeric())
}

/// 是否为安全的相对路径：非空、无内嵌 NUL、每个组件都是普通名字（无根、无 `..`、无 `.`）。
pub(crate) fn is_safe_relative_path(text: &str, max_bytes: usize) -> bool {
    if text.is_empty() || text.len() > max_bytes || text.contains('\0') {
        return false;
    }
    Path::new(text)
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
}

/// 是否为安全的单个文件名：非空、无路径分隔符、无内嵌 NUL、不是 `.` / `..`。
pub(crate) fn is_safe_file_name(text: &str, max_bytes: usize) -> bool {
    if text.is_empty() || text.len() > max_bytes || text.contains(['\0', '/', '\\']) {
        return false;
    }
    let mut components = Path::new(text).components();
    matches!(components.next(), Some(Component::Normal(_))) && components.next().is_none()
}

/// 严格的十进制 `u64` 字符串解析：非空、纯 ASCII 数字、无前导零（`"0"` 本身除外）。
pub(crate) fn parse_decimal_u64(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if bytes.len() > 1 && bytes[0] == b'0' {
        return None;
    }
    text.parse().ok()
}

/// 单元测试共用的临时目录守卫。
#[cfg(test)]
pub(crate) mod test_support {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// `std::env::temp_dir()/gridyard-storage-<kind>-<tag>-<pid>-<n>`；析构时（含断言失败回溯）
    /// 先恢复目录可写再递归删除，保证任何路径下都不遗留目录。
    pub(crate) struct TestDir(PathBuf);

    impl TestDir {
        /// 新建一个空的临时目录。
        pub(crate) fn new(kind: &str, tag: &str) -> std::io::Result<Self> {
            static COUNTER: AtomicU32 = AtomicU32::new(0);
            loop {
                let index = COUNTER.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "gridyard-storage-{kind}-{tag}-{}-{index}",
                    std::process::id()
                ));
                match fs::create_dir(&path) {
                    Ok(()) => return Ok(Self(path)),
                    Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(err) => return Err(err),
                }
            }
        }
    }

    impl std::ops::Deref for TestDir {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    impl AsRef<Path> for TestDir {
        fn as_ref(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            // 只读场景（目录被 chmod 为 0555）结束后仍须能清理
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::test_support::TestDir;
    use super::*;

    const A: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const S: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn hex_helpers_accept_only_exact_lowercase() {
        assert!(is_lower_hex(A, 64));
        assert!(is_lower_hex(S, 32));
        assert!(!is_lower_hex(A, 32));
        assert!(!is_lower_hex(&A.to_uppercase(), 64));
        assert!(!is_lower_hex(&format!("{A}0"), 64));
        assert_eq!(decode_hex32(A).map(|key| key[0]), Some(0x01));
        assert_eq!(decode_hex32(A).map(|key| key[31]), Some(0xef));
        assert!(decode_hex32("zz").is_none());
        assert!(decode_hex32(&A.replace('a', "A")).is_none());
    }

    #[test]
    fn decimal_u64_is_strict() {
        assert_eq!(parse_decimal_u64("0"), Some(0));
        assert_eq!(parse_decimal_u64("10737418240"), Some(10_737_418_240));
        assert_eq!(parse_decimal_u64("18446744073709551615"), Some(u64::MAX));
        assert_eq!(parse_decimal_u64("18446744073709551616"), None);
        assert_eq!(parse_decimal_u64("01"), None);
        assert_eq!(parse_decimal_u64("+1"), None);
        assert_eq!(parse_decimal_u64(" 1"), None);
        assert_eq!(parse_decimal_u64(""), None);
        assert_eq!(parse_decimal_u64("1.0"), None);
    }

    #[test]
    fn path_and_name_safety() {
        assert!(is_safe_relative_path("docs/report.pdf", 4096));
        assert!(is_safe_relative_path("报告.txt", 4096));
        assert!(!is_safe_relative_path("", 4096));
        assert!(!is_safe_relative_path("/etc/passwd", 4096));
        assert!(!is_safe_relative_path("a/../b", 4096));
        assert!(!is_safe_relative_path("../b", 4096));
        assert!(!is_safe_relative_path("./b", 4096));
        assert!(!is_safe_relative_path("a\0b", 4096));
        assert!(!is_safe_relative_path("abc", 2));
        assert!(is_safe_file_name("report (1).pdf", 1024));
        assert!(!is_safe_file_name("a/b", 1024));
        assert!(!is_safe_file_name("a\\b", 1024));
        assert!(!is_safe_file_name("..", 1024));
        assert!(!is_safe_file_name(".", 1024));
    }

    #[test]
    fn error_code_shape() {
        assert!(is_canonical_error_code("DigestMismatch"));
        assert!(is_canonical_error_code("A"));
        assert!(!is_canonical_error_code("digestMismatch"));
        assert!(!is_canonical_error_code(""));
        assert!(!is_canonical_error_code("Has Space"));
        assert!(!is_canonical_error_code(&"A".repeat(65)));
    }

    #[test]
    fn uuid_shape() {
        assert!(is_lower_uuid("0123abcd-ef01-2304-5678-9abcdef01234"));
        assert!(!is_lower_uuid("0123ABCD-ef01-2304-5678-9abcdef01234"));
        assert!(!is_lower_uuid("0123abcd-ef01-2304-56789abcdef01234"));
    }

    #[test]
    fn temp_file_is_exclusive_and_0600() {
        let dir = TestDir::new("unit", "temp-file").unwrap();
        let (path, mut file) =
            create_temp_exclusive(&dir, 4, || Ok(format!(".t.{}.tmp", std::process::id())))
                .unwrap();
        file.write_all(b"payload").unwrap();
        file.sync_all().unwrap();
        drop(file);
        assert_eq!(
            path.file_name().unwrap().to_str(),
            Some(format!(".t.{}.tmp", std::process::id()).as_str())
        );
        // 第二次同名：4 次尝试全部撞名后返回 AlreadyExists，且不产生第二个文件
        let again = create_temp_exclusive(&dir, 4, || Ok(format!(".t.{}.tmp", std::process::id())));
        assert_eq!(
            again.err().map(|err| err.kind()),
            Some(io::ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(fs::read(&path).unwrap(), b"payload");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
    }
}
