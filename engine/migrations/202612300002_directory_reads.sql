-- Directory read APIs (local synthetic-data prototype).
--
-- Keyset indexes for listing tenants, factories, and assets ordered by
-- created_at DESC, id DESC. QR lookup uses the existing
-- UNIQUE (tenant_id, factory_id, qr_code) constraint.

CREATE INDEX idx_tenants_created
    ON tenants (created_at DESC, id DESC);

CREATE INDEX idx_factories_tenant_created
    ON factories (tenant_id, created_at DESC, id DESC);

CREATE INDEX idx_assets_factory_created
    ON assets (tenant_id, factory_id, created_at DESC, id DESC);
