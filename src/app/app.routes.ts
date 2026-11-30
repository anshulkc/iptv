import { Routes } from "@angular/router";
import { SetupComponent } from "./setup/setup.component";
import { HomeComponent } from "./home/home.component";
import { SettingsComponent } from "./settings/settings.component";

export const routes: Routes = [
  { path: "", component: HomeComponent },
  { path: "setup", component: SetupComponent },
  { path: "settings", component: SettingsComponent },
  // Developer page for the design tokens and spartan/ui setup; not linked from the app.
  {
    path: "ui-kit",
    loadComponent: () => import("./ui-kit/ui-kit.component").then((m) => m.UiKitComponent),
  },
];
