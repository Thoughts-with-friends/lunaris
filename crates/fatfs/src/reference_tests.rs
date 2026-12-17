//! Runs random scripts, and compares hashes of every disk access and result
//! with those of the original; see `melonds_ref/fat_replay.c`.

use std::{
    cell::{RefCell, RefMut},
    fmt::Write,
    rc::Rc,
};

use crate::{
    Dir, Disk, Error, FA_READ, FatFs, File, FileInfo, FormatOptions, Result, SECTOR_SIZE, fat_time,
    format,
};

struct TestDisk {
    image: Vec<u8>,
    protected: bool,
    /// The access that fails, counted down to 0.
    fail_in: u32,
    time: u32,
    hash: u64,
}

impl TestDisk {
    fn add(&mut self, val: u32) {
        self.hash = (self.hash ^ u64::from(val)).wrapping_mul(0x100_0000_01B3);
    }

    fn add_bytes(&mut self, data: &[u8]) {
        data.iter().for_each(|byte| self.add((*byte).into()));
    }

    fn add_text(&mut self, text: &str) {
        self.add_bytes(text.as_bytes());
        self.add(0x100);
    }

    fn add_info(&mut self, info: &FileInfo) {
        self.add(info.size);
        self.add(info.time);
        self.add(info.attributes.into());
        self.add_text(&info.name);
        self.add_text(&info.alt_name);
    }

    fn access(&mut self, sector: u32, len: usize) -> Option<std::ops::Range<usize>> {
        if self.fail_in != 0 {
            self.fail_in = self.fail_in.wrapping_sub(1);
            if self.fail_in == 0 {
                return None;
            }
        }
        let start = sector as usize * SECTOR_SIZE;
        let end = start.checked_add(len)?;
        (end <= self.image.len()).then_some(start..end)
    }
}

/// Stays there when mounting fails.
#[derive(Clone)]
struct SharedDisk(Rc<RefCell<TestDisk>>);

impl SharedDisk {
    fn get(&self) -> RefMut<'_, TestDisk> {
        self.0.borrow_mut()
    }
}

impl Disk for SharedDisk {
    fn read(&mut self, sector: u32, data: &mut [u8]) -> bool {
        self.get().read(sector, data)
    }

    fn write(&mut self, sector: u32, data: &[u8]) -> bool {
        self.get().write(sector, data)
    }

    fn sector_count(&self) -> u32 {
        self.get().sector_count()
    }

    fn is_write_protected(&self) -> bool {
        self.get().is_write_protected()
    }

    fn time(&self) -> u32 {
        self.get().time
    }
}

impl Disk for TestDisk {
    fn read(&mut self, sector: u32, data: &mut [u8]) -> bool {
        let Some(range) = self.access(sector, data.len()) else { return false };
        self.add(sector);
        self.add((data.len() >> 9) as u32);
        data.copy_from_slice(&self.image[range]);
        true
    }

    fn write(&mut self, sector: u32, data: &[u8]) -> bool {
        if self.protected {
            return false;
        }
        let Some(range) = self.access(sector, data.len()) else { return false };
        self.add(!sector);
        self.add((data.len() >> 9) as u32);
        self.add_bytes(data);
        self.image[range].copy_from_slice(data);
        true
    }

    fn sector_count(&self) -> u32 {
        (self.image.len() >> 9) as u32
    }

    fn is_write_protected(&self) -> bool {
        self.protected
    }

    fn time(&self) -> u32 {
        self.time
    }
}

/// `FRESULT`
const fn code(res: &Result<()>) -> u32 {
    match res {
        Ok(()) => 0,
        Err(Error::Disk) => 1,
        Err(Error::Internal) => 2,
        Err(Error::NoFile) => 4,
        Err(Error::NoPath) => 5,
        Err(Error::InvalidName) => 6,
        Err(Error::Denied) => 7,
        Err(Error::Exists) => 8,
        Err(Error::WriteProtected) => 10,
        Err(Error::NoFilesystem) => 13,
        Err(Error::FormatAborted) => 14,
        Err(Error::InvalidParameter) => 19,
    }
}

fn empty_disk() -> TestDisk {
    let hash = 0xCBF2_9CE4_8422_2325;
    TestDisk { image: Vec::new(), protected: false, fail_in: 0, time: 0x5000_0000, hash }
}

fn list(fs: &mut FatFs<SharedDisk>, path: &str) -> Result<()> {
    let mut dir: Dir = fs.open_dir(path)?;
    while let Some(info) = fs.read_dir(&mut dir)? {
        fs.disk.get().add_info(&info);
    }
    Ok(())
}

fn path_op(fs: &mut FatFs<SharedDisk>, cmd: &str, args: [u32; 2], paths: [&str; 2]) -> Result<()> {
    let path = paths[0];
    match cmd {
        "list" => list(fs, path),
        "stat" => fs.stat(path).map(|info| fs.disk.get().add_info(&info)),
        "free" => fs.free_clusters().map(|free| fs.disk.get().add(free)),
        "unlink" => fs.unlink(path),
        "mkdir" => fs.mkdir(path),
        "rename" => fs.rename(path, paths[1]),
        "chmod" => fs.chmod(path, args[0] as u8, args[1] as u8),
        "utime" => fs.set_time(path, args[0]),
        _ => unreachable!("{cmd}"),
    }
}

fn file_op(
    fs: &mut FatFs<SharedDisk>,
    cmd: &str,
    [_, len, mut seed, ..]: [u32; 5],
    slot: &mut Option<File>,
) -> Option<Result<()>> {
    let file = slot.as_mut()?;
    let res = match cmd {
        "read" => {
            let (mut data, old) = (vec![0; len as usize], file.position());
            let res = fs.read(file, &mut data);
            let done = file.position().wrapping_sub(old) as usize;
            fs.disk.get().add_bytes(&data[..done]);
            res.map(|count| assert_eq!(count, done))
        }
        "write" => {
            let bytes = std::iter::repeat_with(|| {
                seed = seed.wrapping_mul(69069).wrapping_add(1);
                (seed >> 24) as u8
            });
            let data: Vec<_> = bytes.take(len as usize).collect();
            fs.write(file, &data).map(|_| ())
        }
        "seek" => fs.seek(file, len),
        "truncate" => fs.truncate(file),
        "sync" | "close" => fs.sync(file),
        _ => unreachable!("{cmd}"),
    };
    fs.disk.get().add(file.size());
    fs.disk.get().add(file.position());
    if cmd == "close" {
        *slot = None;
    }
    Some(res)
}

/// Returns the hashes the script asks for.
fn run(script: &str) -> String {
    let verbose = std::env::var_os("SCRIPT_VERBOSE").is_some();
    let mut disk = SharedDisk(Rc::new(RefCell::new(empty_disk())));
    let mut mounted = None;
    let mut files: [Option<File>; 4] = [const { None }; 4];
    let mut hashes = String::new();

    if verbose {
        println!("SCRIPT ");
    }
    for line in script.lines() {
        let mut parts = line.split('\t');
        let mut words = parts.next().unwrap_or_default().split(' ');
        let paths = [(); 2].map(|()| parts.next().unwrap_or_default());
        let cmd = words.next().unwrap_or_default();
        let args = [(); 5].map(|()| words.next().map_or(0, |arg| arg.parse().expect("number")));
        let [a, b, c, d, e] = args;
        let time = disk.time().wrapping_add(0x123_4567);
        disk.get().time = time;

        let res = match (cmd, &mut mounted) {
            ("disk", _) => {
                mounted = None;
                disk.get().image = vec![0; a as usize * SECTOR_SIZE];
                Ok(())
            }
            ("format", _) => {
                mounted = None;
                let (flags, n_fat) = (a as u8, b as u8);
                let options =
                    FormatOptions { format: flags, n_fat, align: c, n_root: d, cluster_size: e };
                format(&mut disk, &options)
            }
            ("mount", _) => {
                files = [const { None }; 4];
                mounted = None;
                FatFs::mount(disk.clone()).map(|fs| mounted = Some(fs))
            }
            ("protect", _) => {
                disk.get().protected = a != 0;
                Ok(())
            }
            ("fail", _) => {
                disk.get().fail_in = a;
                Ok(())
            }
            ("poke", _) => {
                disk.get().image[(a as usize * SECTOR_SIZE).wrapping_add(b as usize)] = c as u8;
                Ok(())
            }
            ("hash", _) => {
                write!(hashes, " {:016X}", disk.get().hash).expect("a string");
                continue;
            }
            (_, None) => continue,
            ("open", Some(fs)) => {
                let slot = &mut files[a as usize];
                *slot = None;
                fs.open(paths[0], b as u8).map(|file| {
                    fs.disk.get().add(file.size());
                    fs.disk.get().add(file.position());
                    *slot = Some(file);
                })
            }
            ("read" | "write" | "seek" | "truncate" | "sync" | "close", Some(fs)) => {
                match file_op(fs, cmd, args, &mut files[a as usize]) {
                    Some(res) => res,
                    None => continue,
                }
            }
            (_, Some(fs)) => path_op(fs, cmd, [a, b], paths),
        };
        disk.get().add(code(&res));
        if verbose {
            println!("{line}: {} {:016X}", code(&res), disk.get().hash);
        }
    }
    hashes
}

struct Rng(u64);

impl Rng {
    const fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn below(&mut self, end: u32) -> u32 {
        self.next().checked_rem(end).expect("not 0")
    }

    fn one_in(&mut self, n: u32) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, vals: &[T]) -> T {
        vals[self.below(vals.len() as u32) as usize]
    }
}

const DIRS: [&str; 9] = [
    "",
    "",
    "/",
    "/dir",
    "/dir/sub",
    "/A Directory",
    "/dir/日本語のフォルダ",
    "\\dir\\",
    "/file.txt",
];

const NAMES: [&str; 41] = [
    "a",
    "b.c",
    "file.txt",
    "FILE.TXT",
    "File.txt",
    "file.TXT",
    "README",
    "readme.markdown",
    "long file name.txt",
    "long file name 2.txt",
    "LONG FILE NAME.txt",
    "longfilename",
    "x.y.z",
    " leading",
    "trailing. ",
    ".hidden",
    "exact len.sav",
    "exactly 26 characters.long",
    "dir",
    "sub",
    "A Directory",
    "日本語のフォルダ",
    "ｶﾅ.txt",
    "ソース.txt",
    "ソ.ソ",
    "漢字漢字漢字.漢字漢",
    "é.txt",
    "É.TXT",
    "😀.png",
    "a+b=c,d;e[f].txt",
    "bad*name",
    "",
    "å",
    "n\u{1}o",
    "ああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああああ",
    "very long name very long name very long name very long name very long name very long name very long name very long name very long name very long name very long name.x",
    "..",
    "name.ext2",
    "thirteen char",
    "thirteen chars and more",
    "乕.txt",
];

/// The names one script uses.
struct Paths {
    dirs: [&'static str; 3],
    names: [&'static str; 6],
}

impl Paths {
    fn new(rng: &mut Rng) -> Self {
        Self { dirs: [(); 3].map(|()| rng.pick(&DIRS)), names: [(); 6].map(|()| rng.pick(&NAMES)) }
    }

    fn path(&self, rng: &mut Rng) -> String {
        let name = if rng.one_in(6) {
            // enough of them to stretch directories, and to collide as short names
            format!("{}{}", rng.pick(&["numbered file ", "n", "ファイル"]), rng.below(40))
        } else {
            rng.pick(&self.names).into()
        };
        format!("{}/{name}", rng.pick(&self.dirs))
    }

    fn any(&self, rng: &mut Rng) -> String {
        if rng.one_in(4) { rng.pick(&DIRS).into() } else { self.path(rng) }
    }
}

fn length(rng: &mut Rng) -> u32 {
    match rng.below(6) {
        0 => rng.below(16),
        1 => rng.below(20) << 9,
        2 => (rng.below(8) << 9).wrapping_add(rng.below(3)),
        3 => rng.below(0x8000),
        _ => rng.below(0x600),
    }
}

/// Lines that format a disk.
fn volume(rng: &mut Rng, index: u32) -> String {
    let (sectors, flags) = match index & 3 {
        0 => (rng.below(1200).wrapping_add(128), 1),
        1 => (rng.below(6000).wrapping_add(4300), 7),
        2 => (rng.below(4000).wrapping_add(66400), 2),
        _ => (rng.below(0x8000).wrapping_add(128), rng.pick(&[1, 3, 7])),
    };
    let flags: u32 = rng.pick(&[0, 8]) | flags;
    let cluster = if index & 3 < 3 { 512 } else { rng.pick(&[0, 1024, 4096, 0x10000]) };
    let align = rng.pick(&[1, 1, 0, 8, 64, 3]);
    let n_root = rng.pick(&[512, 16, 32, 0, 17]);
    format!("disk {sectors}\nformat {flags} {} {align} {n_root} {cluster}\nmount\n", rng.below(4))
}

fn operation(rng: &mut Rng, paths: &Paths) -> String {
    let slot = rng.below(4);
    match rng.below(40) {
        0..=7 => {
            let mode = rng.pick(&[0x01, 0x02, 0x03, 0x07, 0x0A, 0x0B, 0x13, 0x33, 0x30]);
            format!("open {slot} {mode}\t{}", paths.path(rng))
        }
        8..=14 => format!("write {slot} {} {}", length(rng), rng.next()),
        15..=18 => format!("read {slot} {}", length(rng)),
        19..=21 => {
            let ofs = match rng.below(5) {
                0 => rng.below(0x1_0000),
                1 => rng.below(0x2000),
                2 => 0,
                _ => rng.below(16) << 9,
            };
            format!("seek {slot} {ofs}")
        }
        22 => format!("truncate {slot}"),
        23 => format!("sync {slot}"),
        24..=25 => format!("close {slot}"),
        26..=27 => format!("list\t{}", paths.any(rng)),
        28 => format!("stat\t{}", paths.any(rng)),
        29 => "free".into(),
        30..=31 => format!("unlink\t{}", paths.any(rng)),
        32..=34 => format!("mkdir\t{}", paths.any(rng)),
        35..=36 => format!("rename\t{}\t{}", paths.any(rng), paths.any(rng)),
        37 => format!("chmod {} {}\t{}", rng.below(0x40), rng.below(0x40), paths.any(rng)),
        38 => format!("utime {}\t{}", rng.next(), paths.any(rng)),
        _ => "mount".into(),
    }
}

/// Formats many disks.
fn format_script(rng: &mut Rng) -> String {
    let mut script = String::new();
    for _ in 0..30 {
        let sectors = match rng.below(6) {
            0 => rng.below(600_000),
            1 => rng.below(70_000),
            2 => rng.below(400),
            _ => rng.below(10_000),
        };
        let flags = rng.below(16) & 0xB;
        let cluster = rng.pick(&[0, 0, 0, 512, 1024, 4096, 0x10000, 0x20000, 300, 1536]);
        let align = rng.pick(&[1, 1, 0, 8, 64, 3, 128, 0x8000, 0x10000]);
        let (n_fat, n_root) = (rng.below(4), rng.pick(&[512, 16, 32, 0, 17, 1024, 32768, 40000]));
        write!(
            script,
            "disk {sectors}\nformat {flags} {n_fat} {align} {n_root} {cluster}\nmount\nfree\n\
             mkdir\t/dir\nopen 0 10\t/a\nwrite 0 70000 1\nclose 0\nlist\t/\nmount\nfree\nhash\n"
        )
        .expect("a string");
    }
    script
}

fn script(index: u32) -> String {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(u64::from(index).wrapping_add(1)));
    let rng = &mut rng;
    if index >= 64 {
        return format_script(rng);
    }
    let mut script = volume(rng, index);
    script.push_str(
        "mkdir\t/dir\nmkdir\t/A Directory\nmkdir\t/dir/sub\nmkdir\t/dir/日本語のフォルダ\n",
    );
    let paths = Paths::new(rng);
    for i in 0..600 {
        if index >= 40 && rng.one_in(60) {
            // Things that go wrong
            let line = match rng.below(3) {
                0 => "protect 1\nfree\nunlink\t/a\nopen 0 2\t/a\nwrite 1 600 1\nprotect 0".into(),
                1 => format!("fail {}", rng.below(12).wrapping_add(1)),
                _ => {
                    let at = format!("{} {}", rng.pick(&[0, 63]), rng.below(64));
                    let again = if rng.one_in(2) { volume(rng, index) } else { String::new() };
                    format!("poke {at} {}\nmount\n{again}free", rng.below(256))
                }
            };
            writeln!(script, "{line}").expect("a string");
        }
        writeln!(script, "{}", operation(rng, &paths)).expect("a string");
        if i & 0x7F == 0x7F {
            script.push_str("hash\n");
        }
    }
    script.push_str("mount\nlist\t\nlist\t/dir\nfree\nhash\n");
    script
}

#[test]
fn matches_original() {
    let expected: Vec<_> = include_str!("reference/fatfs.txt").lines().collect();
    let dir = std::env::var_os("SCRIPT_DIR").map(std::path::PathBuf::from);
    let mut different = Vec::new();
    for index in 0..72 {
        let script = script(index);
        if let Some(dir) = &dir {
            let path = dir.join(format!("fatfs_{index:03}.txt"));
            std::fs::write(path, &script).expect("SCRIPT_DIR is writable");
        }
        if Some(&*run(&script)) != expected.get(index as usize).copied() {
            different.push(index);
        }
    }
    assert!(different.is_empty(), "scripts differing from FatFs: {different:?}");
}

#[test]
fn reads_what_was_written() {
    let mut disk = empty_disk();
    disk.image = vec![0; 4096 * SECTOR_SIZE];
    format(&mut disk, &FormatOptions { format: 1, ..FormatOptions::default() }).expect("fits");
    let mut fs = FatFs::mount(&mut disk).expect("just formatted");
    let data: Vec<_> = (0..5000_u32).map(|i| i as u8).collect();
    let mut file = fs.open("/Some file.bin", 0x0A).expect("new");
    assert_eq!(fs.write(&mut file, &data), Ok(5000));
    fs.close(file).expect("closed");

    let mut fs = FatFs::mount(fs.into_disk()).expect("still there");
    let mut file = fs.open("some FILE.bin", FA_READ).expect("exists");
    let mut read = vec![0; 6000];
    assert_eq!(fs.read(&mut file, &mut read), Ok(5000));
    assert_eq!(read[..5000], data);
}

#[test]
fn direct_writes_update_the_buffer() {
    let mut disk = empty_disk();
    disk.image = vec![0; 4096 * SECTOR_SIZE];
    let options = FormatOptions { format: 1, cluster_size: 4096, ..FormatOptions::default() };
    format(&mut disk, &options).expect("fits");
    let mut fs = FatFs::mount(&mut disk).expect("just formatted");
    let mut file = fs.open("a", 0x0B).expect("new");
    assert_eq!(fs.write(&mut file, &[1; 1500]), Ok(1500));
    fs.seek(&mut file, 1100).expect("in range"); // Sector 2 is buffered
    fs.seek(&mut file, 512).expect("in range");
    assert_eq!(fs.write(&mut file, &[2; 1024]), Ok(1024));
    fs.seek(&mut file, 1100).expect("in range");
    let mut read = [0; 100];
    assert_eq!(fs.read(&mut file, &mut read), Ok(100));
    assert_eq!(read, [2; 100]);
}

#[test]
fn times() {
    assert_eq!(fat_time(1980, 1, 1, 0, 0, 0), 0x0021_0000);
    assert_eq!(fat_time(2026, 12, 18, 13, 5, 59), 0x5D92_68BD);
}
