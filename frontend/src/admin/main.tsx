import { ConfirmProvider } from "../shared/confirm";
import { mount } from "../shared/mount";
import { AdminApp } from "./App";

mount(
  <ConfirmProvider>
    <AdminApp />
  </ConfirmProvider>,
);
