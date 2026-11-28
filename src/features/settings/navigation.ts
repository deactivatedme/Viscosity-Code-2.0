import { create } from "zustand";

export const settingsNavigation = create<{ open: number }>(() => ({ open: 0 }));
