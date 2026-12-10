use super::GpuChoice;
use crate::{Backend, i18n::text, native};
use std::io::{self, Write};

pub(crate) fn print(gpu: Option<GpuChoice>, out: &mut impl Write) -> native::Result<()> {
    // 先输出可用后端，再统一写标准错误，以免失败原因插进终端里的显卡分组。
    let mut diagnostics = Vec::new();
    let mut found = false;
    if let Some(choice) = gpu {
        let wanted = choice.resolve()?;
        found = write_backends(out, &mut diagnostics, None, native::detect(wanted.as_ref()))?;
    } else {
        match native::adapters() {
            Ok(cards) => {
                for (index, card) in cards.iter().enumerate() {
                    let title = format!("GPU {index}: {}", card.label());
                    found |= write_backends(
                        out,
                        &mut diagnostics,
                        Some(&title),
                        native::detect(Some(card)),
                    )?;
                    writeln!(out)?;
                }
            }
            Err(e) => writeln!(
                diagnostics,
                "{}",
                text!(cli.gpu_enumeration_error, error = e)
            )?,
        }
        let cpu = std::iter::once_with(|| {
            (
                Backend::Software,
                native::probe(Backend::Software, None, None),
            )
        });
        found |= write_backends(out, &mut diagnostics, Some("CPU"), cpu)?;
    }
    out.flush()?;
    let _ = io::stderr().write_all(&diagnostics);
    if !found {
        return Err(text!(launcher.none).into());
    }
    Ok(())
}

fn write_backends(
    out: &mut impl Write,
    diagnostics: &mut impl Write,
    group: Option<&str>,
    probes: impl IntoIterator<Item = (Backend, native::Result<Option<String>>)>,
) -> io::Result<bool> {
    if let Some(title) = group {
        writeln!(out, "{title}")?;
    }
    let mut names = Vec::new();
    for (api, result) in probes {
        match result {
            Ok(_) => {
                names.push(api.argument());
                if group.is_none() {
                    writeln!(out, "{}", api.argument())?;
                }
            }
            Err(e) => {
                if let Some(title) = group {
                    write!(diagnostics, "{title} — ")?;
                }
                writeln!(
                    diagnostics,
                    "{}",
                    text!(cli.detect_error, backend = api.label(), error = e)
                )?;
            }
        }
    }
    if group.is_some() {
        if names.is_empty() {
            writeln!(out, "  {}", text!(launcher.none))?;
        } else {
            writeln!(out, "  {}", names.join(", "))?;
        }
    }
    Ok(!names.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_gpu_remains_visible_and_its_error_names_the_gpu() {
        let title = "GPU 2: Test Adapter [luid:0000000000000003]";
        let (mut out, mut diagnostics) = (Vec::new(), Vec::new());
        let probes = [(Backend::Vulkan, Err("no driver".into()))];
        assert!(!write_backends(&mut out, &mut diagnostics, Some(title), probes).unwrap());
        let listing = String::from_utf8(out).unwrap();
        assert_eq!(listing.lines().next(), Some(title));
        assert!(listing.contains(text!(launcher.none)) && !listing.contains("no driver"));
        let error = String::from_utf8(diagnostics).unwrap();
        assert!(
            error.starts_with(title) && error.contains("Vulkan") && error.contains("no driver")
        );
    }
}
