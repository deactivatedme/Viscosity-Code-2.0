import type { ComponentProps } from "react";
import styles from "./controls.module.css";

type ButtonProps = ComponentProps<"button"> & {
  variant?: "default" | "primary" | "ghost";
  size?: "sm" | "md";
};
export function Button({
  variant = "default",
  size = "md",
  className,
  type = "button",
  ...props
}: ButtonProps) {
  const classes = [styles.button, styles[variant], styles[size], className]
    .filter(Boolean)
    .join(" ");
  return <button {...props} type={type} className={classes} />;
}

type IconButtonProps = Omit<ButtonProps, "variant"> & { label: string };
export function IconButton({
  label,
  size = "md",
  className,
  type = "button",
  ...props
}: IconButtonProps) {
  const classes = [styles.icon, styles[size], className]
    .filter(Boolean)
    .join(" ");
  return (
    <button
      {...props}
      type={type}
      aria-label={label}
      data-tooltip={label}
      className={classes}
    />
  );
}

export function TextInput({ className, ...props }: ComponentProps<"input">) {
  return (
    <input
      {...props}
      className={[styles.input, className].filter(Boolean).join(" ")}
    />
  );
}
