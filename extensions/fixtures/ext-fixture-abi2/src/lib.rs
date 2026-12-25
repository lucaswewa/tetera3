//! A fixture for the loader's tests (P2.10): a library whose table says it is built for
//! ABI 2, which the loader must refuse before reading anything else of it.

tetera_ext_sdk::__export_abi!(2);
