pub mod camera;
pub mod capture;
pub mod cli;
pub mod experiments;
pub mod gpu;
pub mod space;
pub mod view;

use cli::Command;
use space::SpaceKind;

pub fn run<I, S>(args: I) -> Result<(), String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    match cli::parse(args)? {
        Command::Help => {
            println!("{}", cli::overview());
            Ok(())
        }
        Command::List => {
            println!("space-lab experiments:");
            for kind in SpaceKind::ALL {
                println!("  {:<8} {}", kind.name(), kind.description());
            }
            Ok(())
        }
        Command::Capture(invocation) => {
            let report = capture::capture(&invocation)?;
            println!(
                "wrote {} ({}x{}, {:.2} ms total)",
                report.path.display(),
                report.width,
                report.height,
                report.total_ms
            );
            println!("{}", report.summary);
            Ok(())
        }
        Command::View(invocation) => view::view(&invocation),
    }
}
