-- The file of each import, byte for byte as it was uploaded. What the bank printed can then be read again (a field
-- a later release learns to keep, a profile that reads a column better) without asking for the file again, and a
-- backup of the database holds the statements themselves. The size check is the import route's body limit.
create table import_files (
    batch_id uuid primary key,
    household_id uuid not null,
    bytes bytea not null check (length(bytes) between 1 and 10485760),
    foreign key (batch_id, household_id) references import_batches (id, household_id) on delete cascade
);
