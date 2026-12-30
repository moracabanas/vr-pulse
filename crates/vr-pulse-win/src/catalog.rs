use vr_pulse_core::catalog::CatalogEntry;
use vr_pulse_core::error::DomainError;
use vr_pulse_core::ports::CatalogPort;

pub struct WinCatalogAdapter;

impl CatalogPort for WinCatalogAdapter {
    fn services(&self) -> Result<Vec<CatalogEntry>, DomainError> {
        Ok(Vec::new())
    }

    fn running_apps(&self) -> Result<Vec<CatalogEntry>, DomainError> {
        Ok(Vec::new())
    }

    fn installed_apps(&self) -> Result<Vec<CatalogEntry>, DomainError> {
        Ok(Vec::new())
    }
}
