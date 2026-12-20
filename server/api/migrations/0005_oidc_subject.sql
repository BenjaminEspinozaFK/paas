-- Identidad del proveedor OIDC (emisor + `sub`) unida a cada cuenta. Una vez
-- unida, solo esa identidad entra a la cuenta: aunque otra identidad muestre el
-- mismo correo, no puede tomarla.
ALTER TABLE users ADD COLUMN oidc_subject TEXT UNIQUE;
