import type { OrkestrionConfig } from "orkestrion";

export default {
  setup: "cargo install",
  implement: {
    model: "claude-sonnet-5-6",
  },
  spec: {
    model: "claude-opus-5-6",
  },
  verify: {
    commands: ["cargo check"],
  },
  reviews: {
    autoFix: {
      enabled: true,
    },
    ux: {
      enabled: true,
    },
  },
} satisfies OrkestrionConfig;
