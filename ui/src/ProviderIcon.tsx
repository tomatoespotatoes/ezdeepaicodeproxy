import { CSSProperties } from "react";
import { providerFor } from "./providers";

/**
 * A provider mark next to a model id.
 *
 * LobeHub ships two kinds: mono marks that use `currentColor`, and brand marks
 * with their own fills. A mono mark is applied as a CSS mask and tinted, so the
 * OpenAI glyph can be white on a dark surface while Anthropic keeps its clay;
 * a brand mark is shown as it was drawn. Both are local files.
 */
export function ProviderIcon({ model, size = 18 }: { model: string; size?: number }) {
  const provider = providerFor(model);
  if (provider.mono) {
    const style: CSSProperties = {
      width: size,
      height: size,
      background: provider.tint,
      WebkitMaskImage: `url("${provider.file}")`,
      maskImage: `url("${provider.file}")`,
      WebkitMaskRepeat: "no-repeat",
      maskRepeat: "no-repeat",
      WebkitMaskSize: "contain",
      maskSize: "contain",
      WebkitMaskPosition: "center",
      maskPosition: "center",
    };
    return <span className="p-icon" style={style} aria-hidden="true" />;
  }
  return (
    <img className="p-icon" src={provider.file} width={size} height={size} alt="" aria-hidden="true" />
  );
}
