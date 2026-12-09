use std::path::PathBuf;
use anyhow::{anyhow, Result};
pub enum HvrunnerCommand {
	Build,
	Run(HvrunnerArgs),
	Version,
	Help,
}

impl HvrunnerCommand {
	pub fn parse_args<A>(args: A) -> Result<Self>
	where
		A: Iterator<Item = String>,
	{
		let mut args = args.fuse();
		let _argv0 = args.next();
		match args.next().as_deref() {
			None | Some("build") => Ok(Self::Build),
			Some("run") => {
				let executable = args.next().map(PathBuf::from);
				Ok(Self::Run(HvrunnerArgs { executable }))
			}
			Some("--help") | Some("-h") => Ok(Self::Help),
			Some("--version") | Some("-v") => Ok(Self::Version),
			Some(arg) => Err(anyhow!(
				"invalid command: `{}`.\nTry 'hvrunner --help' for more information.",
				arg
			)),
		}
	}
}

#[derive(Debug, Clone)]
pub struct HvrunnerArgs {
	pub executable: Option<PathBuf>,
}
