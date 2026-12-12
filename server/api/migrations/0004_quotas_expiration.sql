-- Cuotas por proyecto: NULL = el valor por defecto de la plataforma.
ALTER TABLE projects
    ADD COLUMN quota_cpu     TEXT,
    ADD COLUMN quota_memory  TEXT,
    ADD COLUMN quota_storage TEXT,
    ADD COLUMN quota_pods    INT,
    -- Fecha de término del proyecto (sus apps se detienen al vencer).
    ADD COLUMN expires_at    TIMESTAMPTZ;

-- Fecha de término de toda la organización (p. ej. el fin de un semestre).
ALTER TABLE organizations ADD COLUMN expires_at TIMESTAMPTZ;
