-- 1.2.0: leagues get an owner (the creator), who can remove members.
-- Run ONCE on an existing database (ALTER TABLE ADD COLUMN is not idempotent; a second run fails harmlessly with "duplicate column"):
--   npx wrangler d1 execute tapomo --remote --file=migrations/001-league-owner.sql
-- Existing leagues keep owner_member_id NULL = no owner. New databases get the column from schema.sql.
ALTER TABLE leagues ADD COLUMN owner_member_id TEXT;
