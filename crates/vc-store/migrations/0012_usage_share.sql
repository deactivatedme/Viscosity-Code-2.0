-- Codeshare: usage caused by a guest's funded send records the share and the guest.
ALTER TABLE usage_records ADD COLUMN share_id TEXT;
ALTER TABLE usage_records ADD COLUMN guest_id TEXT;
