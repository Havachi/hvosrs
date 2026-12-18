use std::{fs::File, io::Write, path::{Path, PathBuf}, process::Stdio};

use cargo_metadata::Metadata;
use thiserror::Error;

use crate::config::Config;

pub fn build(config: &Config) -> Result<i32, BuildError> {
	println!("Building kernel: {}", config.image_path.to_str().unwrap());
	let mut builder = Builder::new(None)?;
	builder.build(&config, &None)
}


pub struct Builder {
	manifest_path: PathBuf,
	project_metadata: Option<Metadata>,
}

impl Builder {
	pub fn new(manifest_path: Option<PathBuf>) -> Result<Self, BuildError> {
		let manifest_path = match manifest_path.or_else(|| {
			std::env::var("CARGO_MANIFEST_DIR")
				.ok()
				.map(|dir| Path::new(&dir).join("Cargo.toml"))
		}) {
			Some(path) => path,
			None => {
				//println!("WARNING: `CARGO_MANIFEST_DIR` env variable not set");
				
				locate_cargo_manifest::locate_manifest()?
			}
		};
		Ok(Builder {
			manifest_path,
			project_metadata: None,
		})
	}
	pub fn manifest_path(&self) -> &Path {
		&self.manifest_path
	}

	pub fn project_metadata(&mut self) -> Result<&Metadata, cargo_metadata::Error> {
		if let Some(ref metadata) = self.project_metadata {
			return Ok(metadata);
		}
		let metadata = cargo_metadata::MetadataCommand::new()
			.manifest_path(&self.manifest_path)
			.exec()?;
		Ok(self.project_metadata.get_or_insert(metadata))
	}

	pub fn build(&mut self, config: &Config, bin_path: &Option<PathBuf>) -> Result<i32, BuildError> {
		self.execute_prebuilder(&config)?;
		self.prepare_ovmf_files()?;
		self.prepare_limine_files()?;
		self.build_kernel()?;
		self.copy_kernel(&bin_path)?;
		self.build_userland_programs()?;
		self.copy_userland_programs()?;
		self.create_limine_iso(&config)?;
		
		Ok(0)	
	}

	fn workspace_root(&mut self) -> Result<PathBuf, BuildError> {
		let metadata = self.project_metadata()?;
		Ok(metadata.workspace_root.clone().into())
	}

	/// Userland binaries as `(package name, binary name)`.
	fn userland_bins(&mut self) -> Result<Vec<(String, String)>, BuildError> {
		let metadata = self.project_metadata()?;
		let userland = metadata.workspace_root.join("userland");
		let members = metadata.workspace_members.clone();
		let mut bins = Vec::new();
		for pkg in &metadata.packages {
			if !members.iter().any(|id| id == &pkg.id) {
				continue;
			}
			if !pkg.manifest_path.starts_with(&userland) {
				continue;
			}
			for target in &pkg.targets {
				if target.is_bin() {
					bins.push((pkg.name.to_string(), target.name.clone()));
				}
			}
		}
		bins.sort_by(|a, b| a.1.cmp(&b.1));
		Ok(bins)
	}

	fn build_kernel(&mut self) -> Result<(), BuildError> {
		println!("Building kernel binary");
		let kernel_dir = self.workspace_root()?.join("kernel");
		let output = std::process::Command::new("cargo")
			.current_dir(kernel_dir)
			.arg("build")
			.arg("--manifest-path")
			.arg("Cargo.toml")
			.arg("--target-dir")
			.arg("../target")
			.stdout(Stdio::piped())
			.output()
			.map_err(|e| {
					eprintln!("Failed to execute command: {}",e);
					BuildError::CargoBuildFailed
				}
			)?;
		if !output.status.success() {
			eprintln!("Cargo build failed:\n{}", String::from_utf8_lossy(&output.stderr));
			return Err(BuildError::CargoBuildFailed);
		}
		Ok(())
	}

	fn execute_prebuilder(&self, config: &Config) -> Result<(), BuildError> {
		let Some(prebuilder) = config.prebuilder.as_ref() else {
			return Ok(());
		};
		std::process::Command::new("sh")
			.arg("-c")
			.arg(prebuilder)
			.stdout(Stdio::piped())
			.output()
			.map_err(|_| BuildError::CargoBuildFailed)?;
		Ok(())
	}

	fn prepare_ovmf_files(&self) -> Result<(), BuildError> {
		std::fs::create_dir_all("./target/ovmf-source").unwrap();
		std::fs::create_dir_all("./target/ovmf").unwrap();
		let prebuilt = ovmf_prebuilt::Prebuilt::fetch(
			ovmf_prebuilt::Source::LATEST,
			"target/ovmf-source"
		)
		.ok()
		.ok_or_else(|| anyhow::anyhow!("Failed fetching OVMF Prebuilt"))
		.unwrap();
		let ovmf_code = prebuilt.get_file(ovmf_prebuilt::Arch::X64, ovmf_prebuilt::FileType::Code);
		let ovmf_vars = prebuilt.get_file(ovmf_prebuilt::Arch::X64, ovmf_prebuilt::FileType::Vars);

		std::fs::copy(ovmf_code, "./target/ovmf/ovmf-code-x86_64.fd")
			.map_err(|e| {
				BuildError::CopyOvmfFromSource(e.to_string())
			})?;
		std::fs::copy(ovmf_vars, "./target/ovmf/ovmf-vars-x86_64.fd")
			.map_err(|e| {
				BuildError::CopyOvmfFromSource(e.to_string())
			})?;
		Ok(())
	}

	fn prepare_limine_files(&self) -> Result<(), BuildError> {
		std::fs::create_dir_all("./target").unwrap();
		
		self.download_limine_binaries()?;
		self.copy_limine_config()?;
		self.copy_limine_binary()?;
		Ok(())
	}

	fn download_limine_binaries(&self) -> Result<(), BuildError> {
		const FILES: &[&str] = &[
			"limine-bios.sys",
			"limine-bios-cd.bin",
			"limine-uefi-cd.bin",
			"BOOTX64.EFI",
			"BOOTIA32.EFI",
		];
		let dir = Path::new("target/limine");
		std::fs::create_dir_all(dir).map_err(|_| BuildError::CreateDirectoryFailed)?;

		for name in FILES {
			let dest = dir.join(name);
			if dest.is_file() && dest.metadata().map(|meta| meta.len() > 0).unwrap_or(false) {
				continue;
			}

			let url = format!(
				"https://github.com/limine-bootloader/limine/raw/refs/heads/v8.x-binary/{name}"
			);
			println!("Downloading Limine {name}");
			let mut response = reqwest::blocking::get(&url).map_err(|error| {
				eprintln!("failed to download {name}: {error}");
				BuildError::CloneLimineBinaryFailed
			})?;
			if !response.status().is_success() {
				eprintln!("failed to download {name}: {}", response.status());
				return Err(BuildError::CloneLimineBinaryFailed);
			}

			let partial = dir.join(format!(".{name}.partial"));
			{
				let mut file = File::create(&partial).map_err(|error| {
					eprintln!("failed to create {partial:?}: {error}");
					BuildError::CloneLimineBinaryFailed
				})?;
				std::io::copy(&mut response, &mut file).map_err(|error| {
					eprintln!("failed to write {name}: {error}");
					BuildError::CloneLimineBinaryFailed
				})?;
			}
			std::fs::rename(&partial, &dest).map_err(|error| {
				eprintln!("failed to save {name}: {error}");
				BuildError::CloneLimineBinaryFailed
			})?;
		}

		Ok(())
	}

	fn copy_limine_config(&self) -> Result<(), BuildError> {
		std::fs::create_dir_all("./target/iso_root/boot/limine").unwrap();
		std::fs::copy("./limine.conf", "./target/iso_root/boot/limine/limine.conf")
			.map_err(|_| BuildError::CopyLimineConfigFailed)?;
		Ok(())
	}

	fn copy_limine_binary(&self) -> Result<(), BuildError> {
		std::fs::create_dir_all("./target/iso_root/EFI/BOOT").unwrap();
		
		std::fs::copy("target/limine/limine-bios.sys", "target/iso_root/boot/limine/limine-bios.sys")
			.map_err(|e| {
				println!("Failed to copy limine-bios.sys: {}", e);
				BuildError::CopyLimineBinaryFailed
			})?;
		std::fs::copy("target/limine/limine-bios-cd.bin", "target/iso_root/boot/limine/limine-bios-cd.bin")
			.map_err(|e| {
				println!("fila to copy limine-bios-cd.bin: {}", e);
				BuildError::CopyLimineBinaryFailed
			})?;
		std::fs::copy("target/limine/limine-uefi-cd.bin", "target/iso_root/boot/limine/limine-uefi-cd.bin")
			.map_err(|e| {
				println!("Failed to copy limine-uefi-cd.bin: {}", e);
				BuildError::CopyLimineBinaryFailed
			})?;
		
		std::fs::copy("target/limine/BOOTX64.EFI", "target/iso_root/EFI/BOOT/BOOTX64.EFI")
			.map_err(|_| BuildError::CopyLimineBinaryFailed)?;
		std::fs::copy("target/limine/BOOTIA32.EFI", "target/iso_root/EFI/BOOT/BOOTIA32.EFI")
			.map_err(|_| BuildError::CopyLimineBinaryFailed)?;
		Ok(())
	}
	
	fn copy_kernel(&mut self, bin_path: &Option<PathBuf>) -> Result<(), BuildError> {
		let root = self.workspace_root()?;
		let iso_kernel = root.join("target/iso_root/boot/kernel");
		std::fs::create_dir_all(&iso_kernel)
			.map_err(|_| BuildError::CreateDirectoryFailed)?;

		let kernel_binary = if let Some(path) = bin_path {
			path.canonicalize().map_err(|e| {
				eprintln!("failed to canonicalize kernel `{}`: {e}", path.display());
				BuildError::CopyKernelBinaryFailed
			})?
		} else {
			root.join("target/x86_64-hvos/debug/kernel.elf")
		};

		std::fs::copy(
			&kernel_binary,
			iso_kernel.join("kernel")
		).map_err(|e| {
			eprintln!("{}: {:#?}", e.to_string(), kernel_binary);
			BuildError::CopyKernelBinaryFailed
		})?;

		Ok(())
	}

	fn build_userland_programs(&mut self) -> Result<(), BuildError> {
		let bins = self.userland_bins()?;
		if bins.is_empty() {
			eprintln!("no userland binaries found");
			return Err(BuildError::CargoBuildFailed);
		}
		let root = self.workspace_root()?;

		let mut packages: Vec<&str> = bins.iter().map(|(package, _)| package.as_str()).collect();
		packages.sort_unstable();
		packages.dedup();

		println!("Building userland programs: {}", packages.join(", "));
		let mut cmd = std::process::Command::new("cargo");
		cmd.current_dir(&root)
			.arg("build")
			.arg("--release")
			.arg("--target")
			.arg("userland/x86_64-unknown-hvos.json")
			.arg("-Zjson-target-spec")
			.arg("-Zbuild-std=core,alloc,compiler_builtins")
			.arg("-Zbuild-std-features=compiler-builtins-mem")
			.arg("--target-dir")
			.arg(root.join("target/userland"));
		for package in packages {
			cmd.arg("-p").arg(package);
		}
		let status = cmd.status().map_err(|e| {
			eprintln!("Failed to execute command: {}", e);
			BuildError::CargoBuildFailed
		})?;
		if !status.success() {
			return Err(BuildError::CargoBuildFailed);
		}
		Ok(())
	}
	
	fn copy_userland_programs(&mut self) -> Result<(), BuildError> {
		let bins = self.userland_bins()?;
		let root = self.workspace_root()?;
		let initrd = root.join("target/initrd");
		let bin_dir = initrd.join("bin");
		std::fs::create_dir_all(&bin_dir).map_err(|_| BuildError::CreateDirectoryFailed)?;

		let release_dir = root.join("target/userland/x86_64-unknown-hvos/release");
		let mut archive_paths = Vec::new();
		for (_, binary) in &bins {
			let src_path = release_dir.join(binary);
			let dest_path = bin_dir.join(binary);
			std::fs::copy(&src_path, &dest_path).map_err(|e| {
				eprintln!("{}: {:#?}", e, src_path);
				BuildError::CopyKernelBinaryFailed
			})?;
			archive_paths.push(format!("bin/{binary}"));
		}

		let initroot = root.join("initroot");
		if initroot.exists() {
			copy_tree(&initroot, &initrd, std::path::Path::new(""), &mut archive_paths)?;
		}

		let target_cpio = File::create(root.join("target/iso_root/initrd"))?;
		let mut o = std::process::Command::new("cpio")
			.current_dir(&initrd)
			.args([
				"-o",
				"-0",
				"-H", "newc"
			])
			.stdin(Stdio::piped())
			.stdout(Stdio::from(target_cpio))
			.spawn()?;
		if let Some(mut stdin) = o.stdin.take() {
			for path in &archive_paths {
				stdin.write_all(path.as_bytes())?;
				stdin.write_all(b"\0")?;
			}
		}

		let _ = o.wait()?;

		Ok(())
	}
	fn create_limine_iso(&self, config: &Config) -> Result<(), BuildError> {
		if let Some(parent) = Path::new(&config.image_path).parent() {
			std::fs::create_dir_all(parent)
				.map_err(|_| BuildError::CreateDirectoryFailed)?;
		}

		self.create_raw_iso(&config)?;
		//self.install_limine_to_iso(&config)?;
		Ok(())
	}

	fn create_raw_iso(&self, config: &Config) -> Result<(), BuildError> {
		std::process::Command::new("xorriso")
			.arg("-as")
			.arg("mkisofs")
			.arg("-b").arg("boot/limine/limine-bios-cd.bin")
			.arg("-no-emul-boot").arg("-boot-load-size").arg("4").arg("-boot-info-table")
			.arg("--efi-boot").arg("boot/limine/limine-uefi-cd.bin")
			.arg("-efi-boot-part").arg("--efi-boot-image").arg("--protective-msdos-label")
			.arg("target/iso_root")
			.arg("-o").arg(config.image_path.clone())
			.stdout(Stdio::piped())
			.output()
			.map_err(|_| BuildError::CreateLimineIsoFailed)?;
		Ok(())
	}

	fn _install_limine_to_iso(&self, config: &Config) -> Result<(), BuildError> {
		std::process::Command::new("target/limine/limine")
			.arg("bios-install")
			.arg(config.image_path.clone())
			.stdout(Stdio::piped())
			.output()
			.map_err(|e| {
				println!("{e}");
				BuildError::InstallLimineToIsoFailed
			})?;
		Ok(())
	}
}


#[derive(Debug, Error)]
pub enum BuildError {
	#[error("Failed to download OVMF firmware: {0}")]
	DownloadOvmfFirmwareFailed(#[from] reqwest::Error),

	#[error("Failed to clone limine binary file(s)")]
	CloneLimineBinaryFailed,

	#[error("Failed to copy limine.conf")]
	CopyLimineConfigFailed,

	#[error("Failed to copy limine binary file(s)")]
	CopyLimineBinaryFailed,

	#[error("Could not find Cargo.toml file starting from current folder: {0:?}")]
	LocateCargoManifest(#[from] locate_cargo_manifest::LocateManifestError),
	
	#[error("Failed to build the kernel through cargo")]
	CargoBuildFailed,

	#[error("Failed to create the Limine ISO")]
	CreateLimineIsoFailed,

	#[error("Failed to copy kernel binary")]
	CopyKernelBinaryFailed,

	#[error("Failed to create empty image")]
	CreateEmptyImgFailed,

	#[error("Failed to format filesystem image")]
	FormatImgFailed,

	#[error("Failed to add directory to filesystem image")]
	AddImgDirectoryFailed,

	#[error("Failed to add content to filesystem image")]
	AddImgContentFailed,

	#[error("Failed to create directory")]
	CreateDirectoryFailed,

	#[error("Failed to install Limine to the ISO")]
	InstallLimineToIsoFailed,

	#[error("Failed to retrieve cargo metadata")]
	CargoMetadataFailed(#[from] cargo_metadata::Error),

	#[error("Failed to create file: {0}")]
	FileCreationFailed(#[from] std::io::Error),

	#[error("Failed to write to file: {0}")]
	FileWriteFailed(std::io::Error),

	#[error("Limine binary file {0} is missing")]
	LimineBinaryMissing(String),

	
	#[error("Failed to copy from source {0}")]
	CopyOvmfFromSource(String),
}


mod locate_cargo_manifest {
	use std::{convert, env, fmt, io, path::PathBuf, string};
	pub fn locate_manifest() -> Result<PathBuf, LocateManifestError> {
		let cargo = env::var("CARGO").unwrap_or("cargo".to_owned());
		let output = std::process::Command::new(cargo)
			.arg("locate-project")
			.output()?;
		if !output.status.success() {
			return Err(LocateManifestError::CargoExecution { stderr: output.stderr });
		}

		let output = String::from_utf8(output.stdout)?;
		let parsed = json::parse(&output)?;
		let root = parsed["root"].as_str().ok_or(LocateManifestError::NoRoot)?;
		Ok(PathBuf::from(root))
	}

	#[derive(Debug)]
	pub enum LocateManifestError {
		Io(io::Error),
		CargoExecution {
			stderr: Vec<u8>,
		},
		StringConversion(string::FromUtf8Error),
		ParseJson(json::Error),
		NoRoot,
	}

	impl fmt::Display for LocateManifestError {
		fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
			match self {
				LocateManifestError::Io(err) => {
					write!(f, "An I/O error occured while trying to execute `cargo locate-project`: {}", err)
				}
				LocateManifestError::CargoExecution { stderr } => {
					write!(f, "The command `cargo locate-project` dit not exit successfully.\n\
					Stderr: {}", String::from_utf8_lossy(stderr))
				}
				LocateManifestError::StringConversion(err) => {
					write!(f, "The output of `cargo locate-project` was not valid UTF-8: {}", err)
				}
				LocateManifestError::ParseJson(err) => {
					write!(f, "The output of `cargo locate-project` was not valid JSON: {}", err)
				}
				LocateManifestError::NoRoot => {
					write!(f, "The JSON output of `cargo locate-project` did not contain the expected \"root\" string.")
				}
			}
		}
	}

	impl std::error::Error for LocateManifestError {
		fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
			match self {
				LocateManifestError::Io(err) => Some(err),
				LocateManifestError::CargoExecution{stderr: _} => None,
				LocateManifestError::StringConversion(err) => Some(err),
				LocateManifestError::ParseJson(err) => Some(err),
				LocateManifestError::NoRoot => None,

			}
		}
	}

	impl convert::From<io::Error> for LocateManifestError {
		fn from(source: io::Error) -> Self {
			LocateManifestError::Io(source)
		}
	}

	impl convert::From<string::FromUtf8Error> for LocateManifestError {
		fn from(source: string::FromUtf8Error) -> Self {
			LocateManifestError::StringConversion(source)
		}
	}

	impl convert::From<json::Error> for LocateManifestError {
		fn from(source: json::Error) -> Self {
			LocateManifestError::ParseJson(source)
		}
	}
}

fn copy_tree(
	src_root: &std::path::Path,
	dst_root: &std::path::Path,
	rel_dir: &std::path::Path,
	archive_paths: &mut Vec<String>,
) -> Result<(), BuildError> {
	if !rel_dir.as_os_str().is_empty() {
		let archive_rel = rel_dir
			.components()
			.map(|c| c.as_os_str().to_string_lossy())
			.collect::<Vec<_>>()
			.join("/");
		archive_paths.push(archive_rel);
	}
	let current_src = src_root.join(rel_dir);
	std::fs::create_dir_all(dst_root.join(rel_dir)).map_err(|_| BuildError::CreateDirectoryFailed)?;
	let entries = std::fs::read_dir(&current_src).map_err(|e| {
		eprintln!("{}: {:#?}", e, current_src);
		BuildError::CopyKernelBinaryFailed
	})?;

    for entry in entries {
        let entry = entry.map_err(|e| {
            eprintln!("{}: {:#?}", e, current_src);
            BuildError::CopyKernelBinaryFailed
        })?;
        let file_type = entry.file_type().map_err(|e| {
            eprintln!("{}: {:#?}", e, entry.path());
            BuildError::CopyKernelBinaryFailed
        })?;
        let rel_path = rel_dir.join(entry.file_name());

        if file_type.is_dir() {
        	copy_tree(src_root, dst_root, &rel_path, archive_paths)?;
        } else if file_type.is_file() {
            let src_path = src_root.join(&rel_path);
            let dst_path = dst_root.join(&rel_path);
            if let Some(parent) = dst_path.parent() {
                std::fs::create_dir_all(parent).map_err(|_| BuildError::CreateDirectoryFailed)?;
            }
            std::fs::copy(&src_path, &dst_path).map_err(|e| {
                eprintln!("{}: {:#?}", e, src_path);
                BuildError::CopyKernelBinaryFailed
            })?;
            let archive_rel = rel_path
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            archive_paths.push(archive_rel);
        }
    }
	Ok(())
}