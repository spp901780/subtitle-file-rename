use once_cell::sync::Lazy;
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone)]
struct MediaFile {
	path: PathBuf,
	stem: String,
	season: u32,
	episode: u32,
}

#[derive(Debug, Clone)]
struct SubtitleFile {
	path: PathBuf,
	stem: String,
	extension: String,
	season: u32,
	episode: u32,
}

static RE_SXXEXX: Lazy<Regex> =
	Lazy::new(|| Regex::new(r"(?i)\bs(\d{1,2})[\s._-]*e(\d{1,3})\b").unwrap());
static RE_X_STYLE: Lazy<Regex> = Lazy::new(|| Regex::new(r"(?i)\b(\d{1,2})x(\d{1,3})\b").unwrap());
static RE_SEASON_EP: Lazy<Regex> = Lazy::new(|| {
	Regex::new(r"(?i)\bseason\s*(\d{1,2}).{0,20}?\b(?:episode|ep|e)\s*(\d{1,3})\b").unwrap()
});
static RE_CN_SEASON_EP: Lazy<Regex> =
	Lazy::new(|| Regex::new(r"第\s*(\d{1,2})\s*季.{0,20}?第\s*(\d{1,3})\s*[集话話]").unwrap());
static RE_CN_EP_ONLY: Lazy<Regex> =
	Lazy::new(|| Regex::new(r"第\s*(\d{1,3})\s*[集话話]").unwrap());
static RE_EP_ONLY: Lazy<Regex> =
	Lazy::new(|| Regex::new(r"(?i)\b(?:episode|ep|e)\s*(\d{1,3})\b").unwrap());

static RE_REMOVE_SE: Lazy<Regex> = Lazy::new(|| {
	Regex::new(
		r"(?ix)
		\bs\d{1,2}[\s._-]*e\d{1,3}\b
		|\b\d{1,2}x\d{1,3}\b
		|\bseason\s*\d{1,2}.{0,20}?(?:episode|ep|e)\s*\d{1,3}\b
		|第\s*\d{1,2}\s*季.{0,20}?第\s*\d{1,3}\s*[集话話]
		|第\s*\d{1,3}\s*[集话話]
		|\b(?:episode|ep|e)\s*\d{1,3}\b
	",
	)
	.unwrap()
});

static RE_NON_ALNUM: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-z0-9]+") .unwrap());

fn main() {
	let args: Vec<String> = env::args().collect();
	let folder = if args.len() > 1 {
		PathBuf::from(&args[1])
	} else {
		match env::current_dir() {
			Ok(p) => p,
			Err(e) => {
				eprintln!("无法获取当前目录: {e}");
				return;
			}
		}
	};

	if !folder.is_dir() {
		eprintln!("指定路径不是有效文件夹: {}", folder.display());
		return;
	}

	let entries = match fs::read_dir(&folder) {
		Ok(rd) => rd,
		Err(e) => {
			eprintln!("读取目录失败: {e}");
			return;
		}
	};

	let mut videos: Vec<MediaFile> = Vec::new();
	let mut subtitles: Vec<SubtitleFile> = Vec::new();

	for entry in entries.flatten() {
		let path = entry.path();
		if !path.is_file() {
			continue;
		}

		let ext = match path.extension().and_then(OsStr::to_str) {
			Some(e) => e.to_ascii_lowercase(),
			None => continue,
		};

		let stem = match path.file_stem().and_then(OsStr::to_str) {
			Some(s) => s.to_string(),
			None => continue,
		};

		let se = parse_season_episode(&stem);
		if is_video_ext(&ext) {
			if let Some((season, episode)) = se {
				videos.push(MediaFile {
					path,
					stem,
					season,
					episode,
				});
			}
		} else if is_subtitle_ext(&ext) {
			if let Some((season, episode)) = se {
				subtitles.push(SubtitleFile {
					path,
					stem,
					extension: ext,
					season,
					episode,
				});
			}
		}
	}

	if videos.is_empty() || subtitles.is_empty() {
		println!(
			"未找到可处理文件。视频: {}，字幕: {}",
			videos.len(),
			subtitles.len()
		);
		return;
	}

	let mut video_map: HashMap<(u32, u32), Vec<MediaFile>> = HashMap::new();
	for v in videos {
		video_map.entry((v.season, v.episode)).or_default().push(v);
	}

	let mut renamed = 0usize;
	let mut skipped = 0usize;

	for sub in subtitles {
		let candidates = match video_map.get(&(sub.season, sub.episode)) {
			Some(c) => c,
			None => {
				skipped += 1;
				continue;
			}
		};

		let Some(best_video) = pick_best_video(&sub, candidates) else {
			skipped += 1;
			continue;
		};

		let target_name = format!("{}.{}", best_video.stem, sub.extension);
		let target_path = best_video.path.with_file_name(target_name);

		if sub.path == target_path {
			continue;
		}

		if target_path.exists() {
			println!(
				"跳过(目标已存在): {} -> {}",
				sub.path.display(),
				target_path.display()
			);
			skipped += 1;
			continue;
		}

		match fs::rename(&sub.path, &target_path) {
			Ok(_) => {
				println!("重命名: {} -> {}", sub.path.display(), target_path.display());
				renamed += 1;
			}
			Err(e) => {
				eprintln!(
					"重命名失败: {} -> {}，原因: {e}",
					sub.path.display(),
					target_path.display()
				);
				skipped += 1;
			}
		}
	}

	println!("完成。成功: {renamed}，跳过: {skipped}");
}

fn is_video_ext(ext: &str) -> bool {
	matches!(
		ext,
		"mkv" | "mp4" | "avi" | "mov" | "m4v" | "ts" | "wmv" | "flv" | "webm"
	)
}

fn is_subtitle_ext(ext: &str) -> bool {
	matches!(ext, "srt" | "ass" | "ssa" | "vtt" | "sub" | "smi" | "idx")
}

fn parse_season_episode(name: &str) -> Option<(u32, u32)> {
	if let Some((s, e)) = captures_to_pair(&RE_SXXEXX, name) {
		return Some((s, e));
	}

	if let Some((s, e)) = captures_to_pair(&RE_X_STYLE, name) {
		return Some((s, e));
	}

	if let Some((s, e)) = captures_to_pair(&RE_SEASON_EP, name) {
		return Some((s, e));
	}

	if let Some((s, e)) = captures_to_pair(&RE_CN_SEASON_EP, name) {
		return Some((s, e));
	}

	if let Some(e) = capture_episode_only(&RE_EP_ONLY, name) {
		return Some((1, e));
	}

	if let Some(e) = capture_episode_only(&RE_CN_EP_ONLY, name) {
		return Some((1, e));
	}

	None
}

fn captures_to_pair(re: &Regex, input: &str) -> Option<(u32, u32)> {
	let caps = re.captures(input)?;
	let s: u32 = caps.get(1)?.as_str().parse().ok()?;
	let e: u32 = caps.get(2)?.as_str().parse().ok()?;

	if (1..=99).contains(&s) && (1..=999).contains(&e) {
		Some((s, e))
	} else {
		None
	}
}

fn capture_episode_only(re: &Regex, input: &str) -> Option<u32> {
	let caps = re.captures(input)?;
	let e: u32 = caps.get(1)?.as_str().parse().ok()?;
	if (1..=999).contains(&e) {
		Some(e)
	} else {
		None
	}
}

fn pick_best_video<'a>(sub: &SubtitleFile, candidates: &'a [MediaFile]) -> Option<&'a MediaFile> {
	if candidates.len() == 1 {
		return candidates.first();
	}

	let sub_tokens = meaningful_tokens(&sub.stem);

	candidates
		.iter()
		.max_by_key(|v| overlap_score(&sub_tokens, &meaningful_tokens(&v.stem)))
}

fn meaningful_tokens(s: &str) -> HashSet<String> {
	let lowered = s.to_ascii_lowercase();
	let removed_se = RE_REMOVE_SE.replace_all(&lowered, " ");
	let cleaned = RE_NON_ALNUM.replace_all(&removed_se, " ");

	cleaned
		.split_whitespace()
		.filter(|t| !is_noise_token(t))
		.map(ToString::to_string)
		.collect()
}

fn overlap_score(a: &HashSet<String>, b: &HashSet<String>) -> usize {
	if a.is_empty() || b.is_empty() {
		return 0;
	}
	a.intersection(b).count()
}

fn is_noise_token(token: &str) -> bool {
	const NOISE: &[&str] = &[
		"1080p", "720p", "2160p", "480p", "x264", "x265", "h264", "h265", "hevc", "aac",
		"dts", "webrip", "webdl", "bluray", "bdrip", "dvdrip", "hdr", "uhd", "proper", "repack",
		"nf", "amzn", "dsnp", "hdtv", "remux", "10bit",
	];
	NOISE.contains(&token)
}
