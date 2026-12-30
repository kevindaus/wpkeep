/**
 * Maps the tokens to Tailwind. `colors` replaces Tailwind's own palette, so a
 * class such as `bg-blue-500` doesn't exist and can't slip in.
 * @type {import('tailwindcss').Config}
 */
export default {
  content: ["./index.html", "./src/**/*.tsx"],
  theme: {
    screens: { md: "720px", xl: "1200px" },
    colors: {
      transparent: "transparent",
      current: "currentColor",
      titlebar: {
        DEFAULT: "var(--titlebar)",
        tab: "var(--titlebar-tab)",
        active: "var(--titlebar-active)",
        text: "var(--titlebar-text)",
        muted: "var(--titlebar-muted)",
        accent: "var(--titlebar-accent)",
      },
      canvas: "var(--canvas)",
      surface: "var(--surface)",
      card: "var(--card)",
      control: {
        DEFAULT: "var(--control)",
        hover: "var(--control-hover)",
        subtle: "var(--control-subtle)",
      },
      disabled: "var(--disabled)",
      line: { DEFAULT: "var(--border)", field: "var(--border-field)" },
      ink: {
        DEFAULT: "var(--text)",
        muted: "var(--text-muted)",
        placeholder: "var(--placeholder)",
      },
      primary: {
        DEFAULT: "var(--primary)",
        hover: "var(--primary-hover)",
        soft: "var(--primary-soft)",
        on: "var(--on-primary)",
      },
      tile: {
        orange: "var(--icon-orange)",
        magenta: "var(--icon-magenta)",
        navy: "var(--icon-navy)",
        on: "var(--on-icon)",
      },
      danger: {
        DEFAULT: "var(--danger)",
        hover: "var(--danger-hover)",
        soft: "var(--danger-soft)",
      },
      success: "var(--success)",
      warning: { DEFAULT: "var(--warning)", soft: "var(--warning-soft)" },
      scrim: "var(--scrim)",
    },
    fontFamily: { sans: "var(--font)" },
    fontSize: {
      meta: ["11px", "16px"],
      base: ["14px", "20px"],
      title: ["20px", "28px"],
    },
    fontWeight: { normal: "400", medium: "500", semibold: "600" },
    borderRadius: {
      none: "0",
      control: "var(--radius-control)",
      tile: "var(--radius-tile)",
      card: "var(--radius-card)",
      full: "9999px",
    },
    boxShadow: { none: "none", float: "0 8px 24px var(--shadow)" },
    extend: {
      width: { sidebar: "var(--sidebar-width)", panel: "var(--panel-width)" },
      height: { titlebar: "var(--titlebar-height)" },
    },
  },
};
