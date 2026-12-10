-- Inicios de sesión OIDC en curso (entre la redirección al proveedor y la
-- vuelta). Duran 10 minutos; del `state` solo se guarda su hash.
CREATE TABLE oidc_logins (
    state_hash    BYTEA PRIMARY KEY,
    code_verifier TEXT NOT NULL,          -- PKCE
    nonce         TEXT NOT NULL,
    invite        TEXT,                   -- invitación a aceptar al volver
    next          TEXT,                   -- ruta de la UI a la que volver
    created_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
