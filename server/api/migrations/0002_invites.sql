-- Invitaciones por link a una organización. Del token solo se guarda su
-- SHA-256: el link completo se muestra una única vez al crearlo.
CREATE TABLE invites (
    id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    token_hash BYTEA NOT NULL UNIQUE,
    org_id     UUID NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    role       TEXT NOT NULL CHECK (role IN ('owner', 'admin', 'developer', 'viewer')),
    created_by UUID REFERENCES users (id) ON DELETE SET NULL,
    max_uses   INT CHECK (max_uses IS NULL OR max_uses > 0),  -- NULL = sin límite
    uses       INT NOT NULL DEFAULT 0,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX invites_org_idx ON invites (org_id);
