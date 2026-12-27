import type { OrkestrionConfig } from "orkestrion";

export default {
  setup: "cargo fetch --locked",
  implement: {
    model: "claude-sonnet-5-6",
  },
  spec: {
    model: "claude-opus-5-6",
  },
  verify: {
    commands: ["./scripts/check"],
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
