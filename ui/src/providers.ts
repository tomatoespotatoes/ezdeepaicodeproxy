/**
 * Provider identity for a model id.
 *
 * The lane names models by family (`claude-haiku-5-5`, `glm-5.3-flash`), not
 * by vendor, so the mapping is a prefix table. Brand marks come from LobeHub's
 * icon set (MIT) and are served from this app, never from a CDN: the window has
 * no guaranteed network and an icon that fails to load would read as a broken
 * model. Colour marks keep their own fills; mono marks are tinted through a CSS
 * mask so they still sit on every dark surface.
 */

export type Provider = {
  key: string;
  label: string;
  file: string;
  /** Mono marks are drawn as a mask so the tint applies. */
  mono: boolean;
  tint: string;
};

const GENERIC: Provider = {
  key: "generic",
  label: "Model",
  file: "/providers/generic.svg",
  mono: true,
  tint: "var(--text-muted)",
};

const PROVIDERS: Record<string, Provider> = {
  anthropic: {
    key: "anthropic",
    label: "Anthropic",
    file: "/providers/anthropic.svg",
    mono: true,
    tint: "#d97757",
  },
  openai: {
    key: "openai",
    label: "OpenAI",
    file: "/providers/openai.svg",
    mono: true,
    tint: "#f7f8f8",
  },
  google: {
    key: "google",
    label: "Google",
    file: "/providers/gemini-color.svg",
    mono: false,
    tint: "#4796e3",
  },
  deepseek: {
    key: "deepseek",
    label: "DeepSeek",
    file: "/providers/deepseek-color.svg",
    mono: false,
    tint: "#4d6bfe",
  },
  zhipu: {
    key: "zhipu",
    label: "Zhipu",
    file: "/providers/zhipu-color.svg",
    mono: false,
    tint: "#3b6be8",
  },
  minimax: {
    key: "minimax",
    label: "MiniMax",
    file: "/providers/minimax-color.svg",
    mono: false,
    tint: "#e2167e",
  },
  xiaomi: {
    key: "xiaomi",
    label: "Xiaomi MiMo",
    file: "/providers/xiaomimimo.svg",
    mono: true,
    tint: "#ff6900",
  },
  qwen: {
    key: "qwen",
    label: "Qwen",
    file: "/providers/qwen-color.svg",
    mono: false,
    tint: "#615ced",
  },
  xai: {
    key: "xai",
    label: "xAI",
    file: "/providers/xai.svg",
    mono: true,
    tint: "#f7f8f8",
  },
  moonshot: {
    key: "moonshot",
    label: "Moonshot",
    file: "/providers/moonshot.svg",
    mono: true,
    tint: "#f7f8f8",
  },
  mistral: {
    key: "mistral",
    label: "Mistral",
    file: "/providers/mistral-color.svg",
    mono: false,
    tint: "#ff7000",
  },
  meta: {
    key: "meta",
    label: "Meta",
    file: "/providers/meta-color.svg",
    mono: false,
    tint: "#0866ff",
  },
  // Muse Ember is a Meta model; this is LobeHub's dark-canvas PNG mark, which
  // reads better at 18px than the multi-colour SVG on a near-black surface.
  metaEmber: {
    key: "metaEmber",
    label: "Meta",
    file: "/providers/meta-dark.png",
    mono: false,
    tint: "#0866ff",
  },
  cohere: {
    key: "cohere",
    label: "Cohere",
    file: "/providers/cohere-color.svg",
    mono: false,
    tint: "#39594d",
  },
  nvidia: {
    key: "nvidia",
    label: "NVIDIA",
    file: "/providers/nvidia-color.svg",
    mono: false,
    tint: "#76b900",
  },
};

const RULES: [RegExp, string][] = [
  [/^claude/, "anthropic"],
  [/^(gpt|chatgpt|o[1-9])/, "openai"],
  [/^(gemini|palm|gemma)/, "google"],
  [/^deepseek/, "deepseek"],
  [/^(glm|chatglm|codegeex)/, "zhipu"],
  [/^minimax/, "minimax"],
  [/^(mimo|xiaomi)/, "xiaomi"],
  [/^(qwen|qwq|qVQ)/i, "qwen"],
  [/^grok/, "xai"],
  [/^(kimi|moonshot)/, "moonshot"],
  [/^(mistral|mixtral|codestral|pixtral)/, "mistral"],
  [/^(llama|meta)/, "meta"],
  [/^muse/, "metaEmber"],
  [/^(command|aya)/, "cohere"],
  [/^nemotron/, "nvidia"],
];

export function providerFor(modelId: string): Provider {
  const id = modelId.trim().toLowerCase();
  for (const [pattern, key] of RULES) {
    if (pattern.test(id)) return PROVIDERS[key];
  }
  return GENERIC;
}
