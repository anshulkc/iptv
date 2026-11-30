import { Routes } from "@angular/router";
import { SetupComponent } from "./setup/setup.component";
import { HomeComponent } from "./home/home.component";
import { SettingsComponent } from "./settings/settings.component";

export const routes: Routes = [
  { path: "", component: HomeComponent },
  { path: "setup", component: SetupComponent },
  { path: "settings", component: SettingsComponent },
];
